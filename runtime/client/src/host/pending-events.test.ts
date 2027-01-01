import { expect } from "@std/expect";
import { FakeTime } from "@std/testing/time";

import { describe, it } from "@commonfabric/test-support/test";

import { reloadForUpdate } from "../boot/reload.ts";
import {
  type Bytes,
  decodeClientMessage,
  encodeMessage,
  type EndSession,
  type EventMessage,
  type EventOutcome,
  type SettledState,
} from "../protocol/mod.ts";
import {
  EVENT_WINDOW,
  PendingEvents,
  PendingEventsStore,
  type UnconfirmedAction,
} from "./pending-events.ts";

function storage() {
  type Queue = ReturnType<PendingEvents["snapshot"]>;
  const data = new Map<string, Queue>();
  return {
    data,
    read: (key: string) => data.get(key),
    write(key: string, records: Queue | undefined) {
      if (records === undefined) data.delete(key);
      else data.set(key, structuredClone(records));
    },
    update(key: string, change: (records?: Queue) => Queue | undefined) {
      return this.write(key, change(this.read(key)));
    },
  };
}

const update = {
  kind: "refused",
  reason: "update-required",
  features: ["next"],
} as const;
const closing = { kind: "closing", reason: "features" } as const;
const labels = ["Create entry", "Rename entry", "Confirm change"];

function events(): EventMessage[] {
  return ["01", "02", "03"].map((clientEventId, i) => ({
    kind: "event",
    clientEventId,
    space: i === 2 ? "bb" : "aa",
    instance: "ab",
    handler: i,
    createdAtMs: 123,
    arguments: Uint8Array.of(i, 255),
    sessionValues: Uint8Array.of(1, 2),
    dependencies: i === 1 ? ["01"] : [],
  }));
}

function track(store: PendingEventsStore) {
  events().forEach((event, i) => store.track(event, labels[i]));
}

function committed(clientEventId: string): EventOutcome {
  return {
    kind: "committed",
    clientEventId,
    generation: 1n,
    positions: { space: 1n },
    result: { kind: "withheld" },
    minted: [],
  };
}

async function sent(store: PendingEventsStore, now = 1) {
  const bytes: Bytes[] = [];
  await store.load();
  store.replay((message) => {
    bytes.push(message);
    return true;
  }, now);
  return bytes;
}

describe("pending-events", () => {
  it("retires a preview and its dependent while retaining reply IDs", () => {
    const queue = new PendingEvents();
    for (const event of events()) queue.add(1, event);
    queue.flush(1, new Map(), () => true);
    queue.cancel("01");
    expect(queue.spaceFor("01")).toBe("aa");
    expect(queue.hasTransmission("01")).toBe(false);
    expect(queue.hasTransmission("02")).toBe(false);
    expect(queue.hasTransmission("03")).toBe(true);
  });

  it("names no delivery in an event for another connection", async () => {
    const statement = Uint8Array.of(7, 0, 0, 0, 0, 0, 0, 0, 1);
    const event = { ...events()[0], statement };
    const again = {
      ...event,
      statement: Uint8Array.of(0, 0, 0, 0, 0, 0, 0, 0, 1),
    };
    const queue = new PendingEvents();
    queue.add(1, event);
    const wire: EventMessage[] = [];
    const flush = () =>
      queue.flush(1, new Map(), (bytes) => {
        const message = decodeClientMessage(bytes);
        if (message.kind === "event") wire.push(message);
        return true;
      });
    flush();
    queue.disconnect([]);
    queue.resend();
    flush();
    expect(wire).toEqual([event, again]);

    const disk = storage();
    const open = () => new PendingEventsStore("server", "actor", "tab", disk);
    const before = open();
    before.track(event, labels[0]);
    expect((await before.persist()).saved).toBe(true);
    expect(await sent(open())).toEqual([encodeMessage(again)]);
  });

  it("replaces the message of an event and keeps what the host added to it", async () => {
    const numbered = Uint8Array.of(7, 0, 0, 0, 0, 0, 0, 0, 1);
    const evidence = Uint8Array.of(4);
    const [first] = events();
    const event = { ...first, statement: numbered, evidence, branch: 2n };
    const stated = {
      ...first,
      sessionValues: Uint8Array.of(3),
      statement: Uint8Array.of(0, 0, 0, 0, 0, 0, 0, 0, 2),
    };
    const message = encodeMessage({
      ...stated,
      statement: Uint8Array.of(7, 0, 0, 0, 0, 0, 0, 0, 2),
      evidence,
      branch: 2n,
    });
    const disk = storage();
    const store = new PendingEventsStore("server", "actor", "tab", disk);
    store.track(event, labels[0]);
    expect((await store.persist()).saved).toBe(true);
    await store.settle({
      kind: "busy",
      clientEventId: first.clientEventId,
      retryAfterMs: Infinity,
    });
    await store.restate(stated);
    const wire: Bytes[] = [];
    store.flush((bytes) => {
      wire.push(bytes);
      return true;
    }, Date.now());
    expect(wire).toEqual([message]);
    const [saved] = disk.data.values();
    expect(saved?.map(({ bytes }) => bytes)).toEqual([message]);
  });

  describe("an event that names an earlier one", () => {
    /** Queues the first and the second event, which names the first. */
    function naming() {
      const queue = new PendingEvents();
      const [first, second, other] = events();
      const named = { ...second, dependencies: [] };
      const stated = { ...named, sessionValues: Uint8Array.of(9) };
      const wire: EventMessage[] = [];
      return {
        queue,
        first,
        named,
        stated,
        other: { ...other, space: first.space },
        add: () => {
          queue.add(1, first);
          queue.add(1, named, undefined, undefined, [], true);
        },
        flush(now = 1) {
          wire.length = 0;
          queue.flush(now, new Map(), (bytes) => {
            const message = decodeClientMessage(bytes);
            if (message.kind === "event") wire.push(message);
            return true;
          });
          return [...wire];
        },
      };
    }

    it("is not sent twice before the first answer to it", () => {
      const { queue, first, named, stated, other, add, flush } = naming();
      add();
      queue.add(1, other);
      expect(flush()).toEqual([first, named, other]);
      const { clientEventId } = first;
      queue.settle([{ kind: "busy", clientEventId, retryAfterMs: 5 }], 1);
      expect(flush(10)).toEqual([first, other]);

      const lacks = {
        kind: "rejected",
        clientEventId: named.clientEventId,
        reason: { class: "dependency" },
      } as const;
      queue.settle([queue.read(lacks)], 10);
      expect(flush(60_000)).toEqual([]);
      expect(queue.restate(stated)).toBe(true);
      expect(flush(60_000)).toEqual([stated, other]);
      expect(queue.read(lacks)).toBe(lacks);
    });

    it("waits for all its values if the server reads no such event", () => {
      const { queue, first, named, stated, other, add, flush } = naming();
      add();
      expect(flush()).toEqual([first, named]);
      queue.disconnect([]);
      expect(queue.nameOthers(false)).toEqual([named.clientEventId]);
      queue.resend();
      const { clientEventId } = named;
      queue.add(1, other, undefined, undefined, [clientEventId]);
      expect(flush()).toEqual([first, other]);

      // It still waits on the connection after that one.
      queue.disconnect([]);
      queue.resend();
      expect(flush()).toEqual([first, other]);
      expect(queue.restate(stated)).toBe(true);
      expect(flush()).toEqual([stated]);
      expect(queue.nameOthers(false)).toEqual([]);
    });

    it("waits also if the page makes it after it knows the server", () => {
      const { queue, first, named, stated, add, flush } = naming();
      queue.nameOthers(false);
      add();
      expect(flush()).toEqual([first]);
      expect(queue.restate(stated)).toBe(true);
      expect(flush()).toEqual([stated]);

      const later = naming();
      later.queue.nameOthers(false);
      later.queue.nameOthers(true);
      later.add();
      expect(later.flush()).toEqual([first, named]);
    });
  });

  it("keeps an event with an unknown answer until the next session, and sends the later ones (T-CONN-19)", () => {
    const queue = new PendingEvents();
    const [first, ...later] = events();
    queue.add(1, first, labels[0]);
    const wire: string[] = [];
    const flush = () =>
      queue.flush(1, new Map(), (bytes) => {
        const message = decodeClientMessage(bytes);
        if (message.kind === "event") wire.push(message.clientEventId);
        return true;
      });
    flush();
    const unknown = {
      kind: "unknown",
      clientEventId: first.clientEventId,
    } as const;
    expect(queue.waiting).toHaveLength(1);
    queue.settle([unknown], 1);
    expect(queue.pending).toBe(false);
    expect(queue.waiting).toEqual([]);
    expect(queue.actions).toHaveLength(1);
    expect(queue.hasTransmission(first.clientEventId)).toBe(false);

    for (const event of later) queue.add(1, event);
    flush();
    expect(wire).toEqual(events().map((e) => e.clientEventId));

    // A gap or a position reset sends events again in the same session.
    const again = () => {
      wire.length = 0;
      queue.disconnect([]);
      const { events } = queue.uncertain();
      expect(events).toEqual([]);
      queue.resend();
      flush();
      return wire;
    };
    expect(again()).toEqual(later.map((e) => e.clientEventId));
    queue.nextSession();
    expect(again()).toEqual(events().map((e) => e.clientEventId));
  });

  for (const known of [true, false]) {
    it(
      (known ? "gives up" : "leaves to the server") +
        " a later event whose dependency is refused after an " +
        (known ? "answer that says busy" : "unknown answer (T-CONN-19)"),
      () => {
        const queue = new PendingEvents();
        const [first] = events();
        const clientEventId = first.clientEventId;
        const later = {
          ...first,
          clientEventId: "09",
          dependencies: [clientEventId],
        };
        queue.add(1, first);
        queue.add(1, later);
        const wire: EventMessage[] = [];
        const flush = () =>
          queue.flush(2, new Map(), (bytes) => {
            const message = decodeClientMessage(bytes);
            if (message.kind === "event") wire.push(message);
            return true;
          });
        flush();
        queue.settle([
          known
            ? { kind: "busy", clientEventId, retryAfterMs: 0 }
            : { kind: "unknown", clientEventId },
        ], 1);

        queue.disconnect([]);
        queue.nextSession();
        queue.resend();
        queue.settle([{
          kind: "rejected",
          clientEventId,
          reason: { class: "unavailable" },
        }], 1);
        wire.length = 0;
        flush();
        // The server still learns what the event depends on.
        expect(wire).toEqual(known ? [] : [later]);
      },
    );
  }

  it("keeps an event with an unknown answer in the journal (T-CONN-19)", async () => {
    const disk = storage();
    const open = () => new PendingEventsStore("server", "actor", "tab", disk);
    const [event] = events();
    const { clientEventId } = event;
    const saved = async () => {
      const store = open();
      await store.load();
      return store.actions.length;
    };
    const store = open();
    store.track(event, labels[0]);
    expect((await store.persist()).saved).toBe(true);
    await store.settle({ kind: "unknown", clientEventId });
    expect(await saved()).toBe(1);
    await store.settle(committed(clientEventId));
    expect(await saved()).toBe(0);
  });

  describe("event window (T-CLIENT-38)", () => {
    const burst = Array.from({ length: 45 }, (_, i): EventMessage => ({
      ...events()[0],
      clientEventId: i.toString(16).padStart(2, "0"),
      createdAtMs: 100 + i,
    }));
    const ids = burst.map((event) => event.clientEventId);

    /** Returns a queue holding the burst and the IDs that each flush sends. */
    function waiting() {
      const queue = new PendingEvents();
      for (const event of burst) queue.add(1, event);
      const wire: string[] = [];
      const flush = (now = 1) => {
        const start = wire.length;
        const retry = queue.flush(now, new Map(), (bytes) => {
          const event = decodeClientMessage(bytes);
          if (event.kind === "event") wire.push(event.clientEventId);
          return true;
        });
        return { retry, sent: wire.slice(start) };
      };
      return { queue, flush };
    }

    it("sends one more event for each answered one, in order", () => {
      const { queue, flush } = waiting();
      expect(flush().sent).toEqual(ids.slice(0, EVENT_WINDOW));
      expect(flush().sent).toEqual([]);
      ids.forEach((id, i) => {
        queue.settle([committed(id)], 1);
        const next = EVENT_WINDOW + i;
        expect(flush().sent).toEqual(ids.slice(next, next + 1));
      });
      expect(queue.pending).toBe(false);
    });

    it("names the events that the server may not have read on this connection", () => {
      const { queue, flush } = waiting();
      expect(queue.unread).toEqual(new Set());
      flush();
      expect(queue.unread).toEqual(new Set(ids.slice(0, EVENT_WINDOW)));
      // A reply shows that the server has read the events before it.
      queue.settle([committed(ids[5])], 1);
      expect(queue.unread).toEqual(new Set(ids.slice(6, EVENT_WINDOW)));
      queue.disconnect([]);
      queue.resend();
      expect(queue.unread).toEqual(new Set());
    });

    it("names the later events that depend on one it may not have read", () => {
      const { queue, flush } = waiting();
      flush();
      const later = (clientEventId: string, dependencies: string[]) =>
        queue.add(0, {
          kind: "event",
          clientEventId,
          space: "aa",
          instance: "bb",
          handler: 1,
          createdAtMs: 100,
          planHash: "10".repeat(32),
          arguments: new Uint8Array(),
          sessionValues: new Uint8Array(),
          dependencies,
        }, "Save");
      later("e0", [ids[0]]);
      later("e1", [ids[EVENT_WINDOW]]);
      later("e2", ["e0"]);
      expect(queue.unread).toEqual(
        new Set([...ids.slice(0, EVENT_WINDOW), "e0", "e2"]),
      );
    });

    it("sends no more than a window of the backlog on a new connection", () => {
      const { queue, flush } = waiting();
      flush();
      queue.settle([committed(ids[0])], 1);
      queue.disconnect([]);
      queue.resend();
      expect(flush().sent).toEqual(ids.slice(1, 1 + EVENT_WINDOW));
      queue.settle([committed(ids[1])], 1);
      expect(flush().sent).toEqual([ids[1 + EVENT_WINDOW]]);
    });

    it("stays within the window when a busy reply makes it send again", () => {
      // The server answers each send, also a second one of a settled event.
      const { queue, flush } = waiting();
      const mailbox: string[] = flush().sent;
      const answered = new Set<string>();
      let unread = mailbox.length;
      for (let now = 1; mailbox.length; now++) {
        const id = mailbox.shift()!;
        const busy = now % 10 === 1;
        if (!busy) answered.add(id);
        queue.settle([
          busy
            ? { kind: "busy", clientEventId: id, retryAfterMs: 1 }
            : committed(id),
        ], now);
        for (const next of flush(now + 1).sent) mailbox.push(next);
        unread = Math.max(unread, mailbox.length);
      }
      expect(unread).toBe(EVENT_WINDOW);
      expect(answered).toEqual(new Set(ids));
      expect(queue.pending).toBe(false);
    });

    it("passes an event that a slow space does not answer", () => {
      const { queue, flush } = waiting();
      flush();
      queue.settle([committed(ids[5])], 1);
      expect(flush().sent).toEqual(ids.slice(EVENT_WINDOW, EVENT_WINDOW + 6));
    });

    it("frees one place for an event that failed before it was sent", () => {
      const { queue, flush } = waiting();
      flush();
      const failed = ids[5];
      queue.unsent(failed);
      queue.settle([{
        kind: "rejected",
        clientEventId: failed,
        reason: { class: "invalid" },
      }], 1);
      expect(flush().sent).toEqual([ids[EVENT_WINDOW]]);
    });

    it("counts a canceled event until the server has read it", () => {
      const { queue, flush } = waiting();
      flush();
      queue.cancel(ids[0]);
      expect(flush().sent).toEqual([]);
      queue.settle([committed(ids[0])], 1);
      expect(flush().sent).toEqual([ids[EVENT_WINDOW]]);
    });

    it("keeps counting the events of a space whose key is not known yet", () => {
      // The transport sends them once it has the key, after the one of `other`.
      const { queue, flush } = waiting();
      const other = { ...burst[0], clientEventId: "ff", space: "ab" };
      for (const id of ids.slice(EVENT_WINDOW - 1)) queue.cancel(id);
      queue.add(1, other);
      expect(flush().sent).toEqual([...ids.slice(0, EVENT_WINDOW - 1), "ff"]);
      const later = { ...burst[0], clientEventId: "fe" };
      queue.add(1, later);
      queue.settle([committed("ff")], 1);
      expect(flush().sent).toEqual(["fe"]);
      for (let i = 0; i < 3; i++) {
        queue.add(1, { ...later, clientEventId: "e" + i });
      }
      expect(flush().sent).toEqual([]);
      queue.settle([committed(ids[1])], 1);
      expect(flush().sent).toEqual(["e0", "e1"]);
    });

    it("does not hold up the backlog of other spaces behind a busy one", () => {
      const queue = new PendingEvents();
      const other = { ...burst[0], clientEventId: "ff", space: "ab" };
      for (const event of [other, ...burst.slice(1)]) queue.add(1, event);
      queue.resend();
      const sent: string[] = [];
      const flush = () =>
        queue.flush(1, new Map(), (bytes) => {
          const event = decodeClientMessage(bytes);
          if (event.kind === "event") sent.push(event.clientEventId);
          return true;
        });
      flush();
      queue.settle([
        { kind: "busy", clientEventId: "ff", retryAfterMs: 10_000 },
      ], 1);
      flush();
      for (const id of ids.slice(1)) {
        queue.settle([committed(id)], 1);
        flush();
      }
      expect(sent).toEqual(["ff", ...ids.slice(1)]);
      expect(queue.pending).toBe(true);
    });

    it("sends every event at once on a new connection", () => {
      const queue = new PendingEvents();
      const other = { ...burst[0], clientEventId: "ff", space: "ab" };
      for (const event of [other, ...burst.slice(1, 3)]) queue.add(1, event);
      const flush = (now: number, paused = new Map()) => {
        const sent: string[] = [];
        const retry = queue.flush(now, paused, (bytes) => {
          const event = decodeClientMessage(bytes);
          if (event.kind === "event") sent.push(event.clientEventId);
          return true;
        });
        return { sent, retry };
      };
      const busy = (retryAfterMs: number) =>
        queue.settle([{ kind: "busy", clientEventId: "ff", retryAfterMs }], 1);
      flush(1);
      busy(300_000);
      queue.disconnect([]);
      queue.resend();
      expect(flush(2).sent).toEqual(["ff", ...ids.slice(1, 3)]);
      queue.resend();
      const paused = new Map([["ab", new Set([1])]]);
      expect(flush(3, paused).sent).toEqual(ids.slice(1, 3));
      busy(300_000);
      queue.add(1, burst[3]);
      expect(flush(4)).toEqual({ sent: [ids[3]], retry: 300_001 });
    });

    it("sends more of the backlog before the tab closes", () => {
      const store = new PendingEventsStore("server", "actor", "tab", storage());
      for (const event of burst) store.track(event, "Type");
      const wire: Bytes[] = [];
      const send = (bytes: Bytes) => wire.push(bytes) > 0;
      store.flush(send, 1);
      expect(wire).toHaveLength(EVENT_WINDOW);
      // The server ends a session at its 33rd unread message, and each of
      // the five views still sends one.
      store.flush(send, 1, 5);
      expect(wire).toEqual(burst.slice(0, 25).map(encodeMessage));
    });
  });

  describe("CALL-18 journal recovery", () => {
    async function restart(reviewed = true) {
      const disk = storage();
      const open = () => new PendingEventsStore("server", "actor", "tab", disk);
      const original = open();
      const event = reviewed
        ? { ...events()[0], evidence: Uint8Array.of(7) }
        : events()[0];
      original.track(event, labels[0]);
      expect((await original.persist()).saved).toBe(true);
      return { open, event, queue: open() };
    }

    const committed = {
      kind: "committed",
      positions: { space: 7n },
      minted: [],
    } as const;
    for (
      const disposition of [
        {
          ...committed,
          result: { kind: "value", value: { kind: "int", value: 42n } },
        },
        { ...committed, result: { kind: "withheld" } },
        { kind: "undisclosed" },
        { kind: "refused", reason: { class: "handler", detail: "closed" } },
        { kind: "fault" },
        { kind: "plan-changed" },
      ] as const
    ) {
      const name = disposition.kind === "committed"
        ? disposition.kind + " " + disposition.result.kind
        : disposition.kind;
      it("returns and clears " + name + " without retrying", async () => {
        const { queue, event, open } = await restart();
        const outcome = {
          ...disposition,
          generation: 1n,
          clientEventId: event.clientEventId,
        };
        const result = await queue.recover(event.clientEventId, (saved) => {
          expect(encodeMessage(saved)).toEqual(encodeMessage(event));
          return Promise.resolve({ kind: "found", outcome });
        });
        expect(result).toEqual(outcome);
        expect(queue.actions).toEqual([]);
        expect(await sent(open())).toEqual([]);
      });
    }

    it("recovers branch actions without querying main or blocking later writes", async () => {
      const disk = storage();
      const open = () => new PendingEventsStore("server", "actor", "tab", disk);
      const before = open();
      const [one, two, three] = events();
      const branch = { ...one, branch: 2n, evidence: undefined };
      const later = { ...three, evidence: undefined, space: one.space };
      before.track(branch, "Branch edit");
      before.track(
        { ...two, branch: 2n, evidence: Uint8Array.of(7) },
        "Reviewed branch action",
      );
      before.track(later, "Main edit");
      expect((await before.persist()).saved).toBe(true);
      const after = open();
      await after.load();
      const problems: string[] = [];
      const queries: string[] = [];
      const writes: Bytes[] = [];
      await after.resume(
        (event) => {
          queries.push(event.clientEventId);
          return Promise.resolve({ kind: "not-recorded", trimmedBeforeMs: 0n });
        },
        (_, problem) => {
          if (problem) problems.push(problem);
        },
        () =>
          after.replay((bytes) => {
            writes.push(bytes);
            return true;
          }),
        (error) => {
          throw error;
        },
      );
      expect(queries).toEqual([later.clientEventId]);
      expect(problems).toEqual(["unknowable"]);
      expect(writes).toEqual([encodeMessage(branch), encodeMessage(later)]);
    });

    it("sends the changes of other spaces while one space cannot be opened", async () => {
      using time = new FakeTime();
      const queue = new PendingEventsStore("server", "actor", "tab", storage());
      const [one, , three] = events().map((event) => ({
        ...event,
        dependencies: [],
        evidence: undefined,
      }));
      const closed = { ...one, clientEventId: "c1", space: "cc" };
      const behind = { ...one, clientEventId: "c2", space: "cc" };
      const open = { ...three, space: "aa" };
      for (const event of [closed, behind, open]) queue.track(event, "Edit");
      const flushed: string[] = [];
      const flush = () => {
        queue.flush((bytes) => {
          const event = decodeClientMessage(bytes);
          if (event.kind === "event") flushed.push(event.clientEventId);
          return true;
        }, Date.now());
      };
      flush();
      flushed.length = 0;
      let opened = false;
      const asked: string[] = [];
      await queue.resume(
        (event) => {
          asked.push(event.clientEventId);
          return Promise.resolve(
            opened || event.space === "aa"
              ? { kind: "not-recorded", generation: 0n, trimmedBeforeMs: 0n }
              : { kind: "busy", retryAfterMs: 1000 },
          );
        },
        () => {
          throw new Error("Nothing has settled");
        },
        flush,
        (error) => {
          throw error;
        },
      );
      expect(flushed).toEqual([open.clientEventId]);
      // One answer holds for every change to the space.
      expect(asked).toEqual(["c1", open.clientEventId]);

      opened = true;
      await time.tickAsync(999);
      expect(asked).toHaveLength(2);
      await time.tickAsync(1);
      await time.runMicrotasks();
      expect(asked.slice(2)).toEqual(["c1", "c2"]);
      expect(flushed).toEqual([open.clientEventId, "c1", "c2"]);
      queue.stopRecovery();
    });

    it("asks a closed space again only after its delay, also for another change", async () => {
      using time = new FakeTime();
      const queue = new PendingEventsStore("server", "actor", "tab", storage());
      const [one] = events();
      for (const clientEventId of ["c1", "c2"]) {
        const event = { ...one, dependencies: [], evidence: undefined };
        queue.track({ ...event, clientEventId, space: "cc" }, "Edit");
      }
      queue.flush(() => true, Date.now());
      const asked: string[] = [];
      await queue.resume(
        ({ clientEventId }) => {
          asked.push(clientEventId);
          // The server still runs the first change. Its space closes then.
          return Promise.resolve(
            clientEventId === "c1" && asked.length === 1
              ? { kind: "admitted" }
              : { kind: "busy", retryAfterMs: 60_000 },
          );
        },
        () => {
          throw new Error("Nothing has settled");
        },
        () => {},
        (error) => {
          throw error;
        },
      );
      expect(asked).toEqual(["c1", "c2"]);
      await time.tickAsync(59_999);
      await time.runMicrotasks();
      expect(asked).toHaveLength(2);
      await time.tickAsync(1);
      await time.runMicrotasks();
      expect(asked).toHaveLength(3);
      queue.stopRecovery();
    });

    it("holds admitted events on reconnect and resumes the same bytes only after a conclusive miss", async () => {
      const { queue, event, open } = await restart(false);
      const lookup = (state: SettledState) =>
        queue.recover(event.clientEventId, () => Promise.resolve(state));
      expect(await lookup({ kind: "admitted" })).toEqual({ kind: "admitted" });
      queue.reconnect();
      expect(await sent(queue)).toEqual([]);
      expect(await sent(open())).toEqual([]);
      expect(queue.actions).toHaveLength(1);
      expect(await lookup({ kind: "not-recorded", trimmedBeforeMs: 122n }))
        .toEqual({ kind: "not-applied" });
      expect(await sent(queue)).toEqual([encodeMessage(event)]);
      expect(await sent(open())).toEqual([encodeMessage(event)]);
    });

    it("neither sends nor drops an event whose lookup has an unknown answer (T-CONN-19)", async () => {
      const { queue, event, open } = await restart();
      const unknown = { kind: "unknown" } as const;
      expect(
        await queue.recover(
          event.clientEventId,
          () => Promise.resolve(unknown),
        ),
      ).toEqual(unknown);
      expect(await sent(queue)).toEqual([]);
      expect(await sent(open())).toEqual([]);
      expect(queue.actions).toHaveLength(1);
    });

    it("keeps a query refusal distinct from an event refusal", async () => {
      const { queue, event, open } = await restart();
      const rejection = {
        kind: "rejected",
        reason: { class: "not-found" },
      } as const;
      expect(
        await queue.recover(
          event.clientEventId,
          () => Promise.resolve(rejection),
        ),
      ).toEqual(rejection);
      expect(await sent(open())).toEqual([]);
      expect(queue.actions).toHaveLength(1);
    });

    it("does not clear an unrelated entry on a mismatched receipt", async () => {
      const { queue, event, open } = await restart();
      await expect(queue.recover(event.clientEventId, () =>
        Promise.resolve({
          kind: "found",
          outcome: { generation: 1n, clientEventId: "ff", kind: "undisclosed" },
        }))).rejects.toThrow("Mismatched receipt");
      const restored = open();
      expect(await sent(restored)).toEqual([]);
      expect(restored.actions).toHaveLength(1);
    });

    it("preserves busy deadlines and serializes lookups through a transport failure", async () => {
      const { queue, event } = await restart(false);
      const id = event.clientEventId;
      expect(await sent(queue, 0)).toEqual([encodeMessage(event)]);
      await queue.settle(
        { kind: "busy", clientEventId: id, retryAfterMs: 10 },
        1,
      );
      const wait = Promise.withResolvers<SettledState>();
      const lookup = queue.recover(id, () => wait.promise);
      expect(await sent(queue, 20)).toEqual([]);
      expect(
        await queue.recover(id, () => {
          throw new Error("duplicate");
        }),
      ).toBeUndefined();
      wait.reject(new Error("disconnected"));
      await expect(lookup).rejects.toThrow("disconnected");
      await queue.recover(
        id,
        () => Promise.resolve({ kind: "not-recorded", trimmedBeforeMs: 0n }),
      );
      expect(await sent(queue, 10)).toEqual([]);
      expect(await sent(queue, 11)).toEqual([encodeMessage(event)]);
    });

    for (const trimmedBeforeMs of [123n, 124n]) {
      it("preserves uncertainty at cutoff " + trimmedBeforeMs, async () => {
        const { queue, event, open } = await restart();
        expect(
          await queue.recover(
            event.clientEventId,
            () => Promise.resolve({ kind: "not-recorded", trimmedBeforeMs }),
          ),
        ).toEqual({ kind: "outside-retry-window" });
        queue.reconnect();
        expect(await sent(queue)).toEqual([]);
        expect(await sent(open())).toEqual([]);
        expect(queue.actions).toHaveLength(1);
      });
    }
  });

  for (const end of [update, closing]) {
    it("replays three exact wire images after " + end.reason, async () => {
      const disk = storage();
      const open = () => new PendingEventsStore("server", "actor", "tab", disk);
      const original = open();
      track(original);
      let reloads = 0;
      await reloadForUpdate(end, original, () => {
        expect(disk.data.size).toBe(1);
        reloads++;
      }, () => {
        throw new Error("Unexpected prompt");
      });
      expect(reloads).toBe(1);
      const after = open();
      expect(await sent(after)).toEqual(events().map(encodeMessage));
      expect(await sent(after)).toEqual([]);
      expect(after.actions.map((a) => a.label)).toEqual(labels);
      for (const [i, event] of events().entries()) {
        const outcome = {
          kind: "committed",
          generation: 1n,
          clientEventId: event.clientEventId,
          positions: { space: BigInt(i + 1) },
          minted: [],
          result: { kind: "withheld" },
        } as const;
        await after.settle(outcome);
        await after.settle(outcome);
        expect(await sent(open())).toEqual(
          events().slice(i + 1).map(encodeMessage),
        );
      }
      expect(disk.data.size).toBe(0);
    });
  }

  it("keeps busy attempts, orders dependencies and forgets refused actions", async () => {
    const disk = storage();
    const open = () => new PendingEventsStore("server", "actor", "tab", disk);
    const before = open();
    track(before);
    before.track({
      ...events()[2],
      clientEventId: "04",
      space: "cc",
      evidence: Uint8Array.of(7),
    }, "Review");
    expect((await before.persist()).saved).toBe(true);
    const after = open();
    await sent(after);
    await after.settle(
      { clientEventId: "01", kind: "busy", retryAfterMs: 20 },
      1,
    );
    expect(await sent(after, 20)).toEqual([]);
    expect(await sent(after, 21)).toEqual(
      events().slice(0, 2).map(encodeMessage),
    );
    await after.settle({
      clientEventId: "01",
      kind: "rejected",
      reason: { class: "policy" },
    });
    after.reconnect();
    expect(await sent(after)).toEqual([encodeMessage(events()[2])]);
    const [text] = disk.data.values();
    expect(text[0].bytes).toBeInstanceOf(Uint8Array);
    expect(Object.keys(text[0]).sort()).toEqual(
      ["bytes", "clientEventId", "instance", "label", "space"],
    );
    expect(await sent(open())).toEqual([encodeMessage(events()[2])]);
  });

  describe("a change behind one that waits (CLIENT-24)", () => {
    const [join, tick, publish, note] = ["0a", "0b", "0c", "0d"];
    const all = [join, tick, publish, note];

    /**
     * A page with four changes of one space. `publish` depends on `join`. The
     * server answers `join` with `busy`, and sends nothing for the others.
     */
    function page(retryAfterMs: number) {
      const queue = new PendingEvents();
      const independentOf = [[], [join], [tick], [join, publish]];
      const add = (id: string, i: number) => {
        const event = { ...events()[0], clientEventId: id };
        queue.add(1, event, undefined, undefined, independentOf[i]);
      };
      const flush = (now: number) => {
        const sent: string[] = [];
        const retry = queue.flush(now, new Map(), (bytes) => {
          const event = decodeClientMessage(bytes);
          if (event.kind === "event") sent.push(event.clientEventId);
          return true;
        });
        return { sent, retry };
      };
      const busy = (now: number, id = join, delay = retryAfterMs) =>
        queue.settle([
          { kind: "busy", clientEventId: id, retryAfterMs: delay },
        ], now);
      add(join, 0);
      expect(flush(0).sent).toEqual([join]);
      busy(0);
      all.slice(1).forEach((id, i) => add(id, i + 1));
      return { queue, flush, busy };
    }

    it("is sent after five seconds if it can run first", () => {
      const { queue, flush, busy } = page(30_000);
      expect(flush(4999)).toEqual({ sent: [], retry: 5000 });
      expect(flush(5000)).toEqual({ sent: [tick, note], retry: 30_000 });
      queue.settle([committed(tick), committed(note)], 5100);
      expect(flush(29_999).sent).toEqual([]);
      expect(flush(30_000).sent).toEqual([join, publish]);
      busy(30_100);
      busy(30_100, publish, 100);
      expect(flush(30_200)).toEqual({ sent: [], retry: 60_100 });
      expect(flush(60_100).sent).toEqual([join, publish]);
    });

    it("keeps its place if the delay is short or nearly over", () => {
      const short = page(4000);
      expect(short.flush(3999)).toEqual({ sent: [], retry: 4000 });
      expect(short.flush(4000).sent).toEqual(all);
      const late = page(30_000);
      expect(late.flush(29_001)).toEqual({ sent: [], retry: 30_000 });
      expect(late.flush(30_000).sent).toEqual(all);
    });

    it("waits for an earlier one whose result the page has to ask for", () => {
      const { queue, flush } = page(30_000);
      queue.hold(join, true);
      expect(flush(10_000)).toEqual({ sent: [], retry: undefined });
      queue.hold(join, false);
      expect(flush(30_000).sent).toEqual(all);
    });

    it("is not sent twice when the server answers an earlier one again", () => {
      const { flush, busy } = page(30_000);
      expect(flush(5000).sent).toEqual([tick, note]);
      flush(30_000);
      busy(30_001);
      expect(flush(35_001).sent).toEqual([]);
    });
  });

  it("keeps actions separate across principals, deployments and tabs", async () => {
    const disk = storage();
    const first = new PendingEventsStore("one", "user", "tab", disk);
    track(first);
    await first.persist();
    expect(await sent(new PendingEventsStore("two", "user", "tab", disk)))
      .toEqual(
        [],
      );
    expect(await sent(new PendingEventsStore("one", "other", "tab", disk)))
      .toEqual(
        [],
      );
    expect(await sent(new PendingEventsStore("one", "user", "next", disk)))
      .toEqual(
        [],
      );
    expect(await sent(new PendingEventsStore("one", "user", "tab", disk)))
      .toHaveLength(3);
  });

  for (const fault of ["read", "quota", "abort"]) {
    it(
      "waits for a choice with the full action list on " + fault + " failure",
      async () => {
        const pending = new PendingEventsStore("origin", "actor", "tab", {
          ...storage(),
          read() {
            if (fault === "read") throw new Error("unavailable");
            return undefined;
          },
          write() {
            if (fault === "abort") return Promise.reject(new Error("Aborted"));
            if (fault === "quota") {
              throw new DOMException("Full", "QuotaExceededError");
            }
          },
        });
        track(pending);
        let reloads = 0;
        let choose: (() => void) | undefined;
        let reported: readonly UnconfirmedAction[] = [];
        await reloadForUpdate(
          update,
          pending,
          () => reloads++,
          (actions, proceed) => {
            reported = actions;
            choose = proceed;
          },
        );
        expect(reloads).toBe(0);
        expect(reported).toEqual(
          events().map(({ clientEventId, space, instance }, i) => ({
            clientEventId,
            space,
            instance,
            label: labels[i],
          })),
        );
        expect(pending.actions).toEqual(reported);
        choose!();
        choose!();
        expect(reloads).toBe(1);
      },
    );
  }

  it("preserves the original snapshot when stored routing metadata is inconsistent", async () => {
    const disk = storage();
    const open = () => new PendingEventsStore("server", "actor", "tab", disk);
    const first = open();
    track(first);
    await first.persist();
    const [[key, text]] = disk.data;
    const corrupt = structuredClone(text);
    corrupt[2].space = "ee";
    disk.write(key, corrupt);
    const fresh = open();
    await expect(fresh.load()).rejects.toThrow();
    expect(fresh.actions).toEqual([]);
    expect((await fresh.persist()).saved).toBe(false);
    expect(disk.read(key)).toEqual(corrupt);
  });

  it("leaves restart, expiry and other refusals to the session transport", async () => {
    const disk = storage();
    const store = new PendingEventsStore("server", "actor", "tab", disk);
    track(store);
    const ends: EndSession[] = [{ kind: "closing", reason: "expired" }, {
      kind: "closing",
      reason: "restart",
    }, { kind: "refused", reason: "features", features: ["future"] }];
    const fail = () => {
      throw new Error("Unexpected reload");
    };
    for (const end of ends) {
      expect(await reloadForUpdate(end, store, fail, fail)).toBe(false);
    }
    expect(disk.data.size).toBe(0);
  });
});
