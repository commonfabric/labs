import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { PendingEvents } from "../../src/host/pending-events.ts";
import {
  decodeClientMessage,
  type EventMessage,
  type EventOutcome,
} from "../../src/protocol/mod.ts";

const empty = new Uint8Array();

/** An event of the space `space`, both named by one byte. */
function event(id: number, space = 1): EventMessage {
  const hex = (n: number) => n.toString(16).padStart(2, "0");
  return {
    kind: "event",
    clientEventId: hex(id),
    space: hex(space),
    instance: "aa",
    handler: 1,
    createdAtMs: 100,
    dependencies: [],
    arguments: empty,
    sessionValues: empty,
  };
}

const committed = (id: number): EventOutcome => ({
  clientEventId: event(id).clientEventId,
  kind: "committed",
  generation: 1n,
  positions: { space: 1n },
  minted: [],
  result: { kind: "value", value: { kind: "unit" } },
});

/** Sends what is ready, and returns the messages in order. */
function flush(events: PendingEvents): EventMessage[] {
  const sent: EventMessage[] = [];
  events.flush(100, new Map(), (bytes) => {
    const message = decodeClientMessage(bytes);
    if (message.kind !== "event") throw new Error("Unexpected message");
    sent.push(message);
    return true;
  });
  return sent;
}

const ids = (events: readonly EventMessage[]) =>
  events.map(({ clientEventId }) => clientEventId);

describe("PendingEvents", () => {
  describe(".addUnsigned()", () => {
    it("keeps the event and the later ones of its space, and sends the others", () => {
      const events = new PendingEvents();
      events.add(1, event(1));
      events.addUnsigned(1, event(2));
      events.add(1, event(3));
      events.add(1, event(4, 2));
      expect(ids(flush(events))).toEqual(["01", "04"]);
      events.settle([committed(1)], 100);
      expect(flush(events)).toEqual([]);
    });

    it("keeps the event from a journal, which would send it without evidence", () => {
      const events = new PendingEvents();
      events.add(1, event(1));
      events.addUnsigned(1, event(2));
      expect(events.neverSent.map(decodeClientMessage)).toEqual([event(1)]);
    });

    it("asks for a new gesture when the connection breaks", () => {
      const events = new PendingEvents();
      events.addUnsigned(1, event(1));
      expect(events.uncertain().failures).toEqual(
        new Map([["01", "fresh-gesture-required"]]),
      );
    });
  });

  describe(".sign()", () => {
    it("sends the event with its evidence, before the later ones", () => {
      const events = new PendingEvents();
      events.addUnsigned(1, event(1));
      events.add(1, event(2));
      const signed = { ...event(1), evidence: Uint8Array.of(7) };
      events.sign(signed);
      expect(flush(events)).toEqual([signed, event(2)]);
    });

    it("throws for an event that is not a reviewed one", () => {
      const events = new PendingEvents();
      events.add(1, event(1));
      expect(() => events.sign(event(1))).toThrow("Unknown reviewed event");
      expect(() => events.sign(event(2))).toThrow("Unknown reviewed event");
    });
  });

  describe(".unanswered()", () => {
    it("counts only the events before the named one", () => {
      const events = new PendingEvents();
      expect(events.unanswered()).toBe(false);
      events.add(1, event(1));
      events.addUnsigned(1, event(2));
      events.add(1, event(3));
      expect(events.unanswered()).toBe(true);
      expect(events.unanswered("02")).toBe(true);
      flush(events);
      expect(events.unanswered("02")).toBe(true);
      events.settle([committed(1)], 100);
      expect(events.unanswered("02")).toBe(false);
      expect(events.unanswered()).toBe(true);
    });
  });
});
