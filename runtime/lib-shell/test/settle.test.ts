import { expect } from "@std/expect";
import { FakeTime } from "@std/testing/time";

import type {
  Described,
  EventMessage,
  EventOutcome,
} from "@commonfabric/client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import { DirectoryBusy } from "../src/row/device-identity.ts";
import {
  describeSettled,
  invokeSettled,
  lookupSettled,
  resolveSettled,
} from "../src/row/settle.ts";

const clientEventId = "01".repeat(32);

const event: EventMessage = {
  kind: "event",
  clientEventId,
  space: "02".repeat(32),
  instance: "03".repeat(32),
  planHash: "04".repeat(32),
  handler: 7,
  createdAtMs: 1,
  arguments: new Uint8Array(),
  sessionValues: new Uint8Array(),
  dependencies: [],
};

const committed: EventOutcome = {
  kind: "committed",
  clientEventId,
  generation: 0n,
  positions: { space: 1n, user: 0n },
  result: { kind: "withheld" },
  minted: [],
};
const late: EventOutcome = {
  kind: "rejected",
  clientEventId,
  reason: { class: "unavailable" },
};
const busy = (retryAfterMs: number): EventOutcome => ({
  kind: "busy",
  clientEventId,
  retryAfterMs,
});

/** Gives `answers` in turn, then the last one again, and records each request. */
function server<Request, Answer>(...answers: Answer[]) {
  const requests: { at: number; request: Request }[] = [];
  const start = Date.now();
  return {
    requests,
    ask(request: Request) {
      requests.push({ at: Date.now() - start, request });
      return Promise.resolve(
        answers[Math.min(requests.length, answers.length) - 1],
      );
    },
  };
}

/** Advances the clock from one wait to the next until `result` is there. */
async function elapse<T>(time: FakeTime, result: Promise<T>): Promise<T> {
  let waiting = true;
  const done = result.finally(() => waiting = false);
  while (waiting) await time.nextAsync();
  return done;
}

describe("settle", () => {
  describe("invokeSettled()", () => {
    it("commits the same event after misses and busy answers", async () => {
      using time = new FakeTime();
      const { ask, requests } = server<EventMessage, EventOutcome>(
        late,
        busy(40),
        late,
        committed,
      );
      const outcome = invokeSettled({ invoke: ask }, event);
      expect(await elapse(time, outcome)).toBe(committed);
      // Each repeat carries the event itself, and so its ID and its time.
      expect(requests.map(({ request }) => request === event)).toEqual([
        true,
        true,
        true,
        true,
      ]);
      // A hint sets the wait. Without one, the wait doubles.
      expect(requests.map(({ at }) => at)).toEqual([0, 250, 290, 1290]);
    });

    it("sends the event again after a busy lookup for it", async () => {
      using time = new FakeTime();
      const sent: EventMessage[] = [];
      const invoke = (event: EventMessage) => {
        sent.push(event);
        return sent.length === 1
          ? Promise.reject(new DirectoryBusy())
          : Promise.resolve(committed);
      };
      expect(await elapse(time, invokeSettled({ invoke }, event))).toBe(
        committed,
      );
      expect(sent).toEqual([event, event]);
    });

    it("returns the last answer when the budget is spent", async () => {
      using time = new FakeTime();
      const { ask, requests } = server<EventMessage, EventOutcome>(late);
      const outcome = invokeSettled({ invoke: ask }, event, 1_000);
      expect(await elapse(time, outcome)).toBe(late);
      expect(requests.map(({ at }) => at)).toEqual([0, 250, 750]);
    });

    const final: [string, EventOutcome][] = [
      ["a commit", committed],
      ["a rejection for another reason", {
        kind: "rejected",
        clientEventId,
        reason: { class: "not-found" },
      }],
      // The server recorded this one, so a repeat gives the same receipt.
      ["a recorded refusal as unavailable", {
        kind: "refused",
        clientEventId,
        generation: 0n,
        reason: { class: "unavailable" },
      }],
      ["a changed plan", {
        kind: "plan-changed",
        clientEventId,
        generation: 0n,
      }],
    ];
    for (const [name, answer] of final) {
      it("returns " + name + " after one attempt", async () => {
        const { ask, requests } = server<EventMessage, EventOutcome>(answer);
        expect(await invokeSettled({ invoke: ask }, event)).toBe(answer);
        expect(requests.length).toBe(1);
      });
    }

    it("passes on a failure of the connection", async () => {
      const invoke = () => Promise.reject(new Error("Connection closed"));
      await expect(invokeSettled({ invoke }, event)).rejects.toThrow(
        "Connection closed",
      );
    });
  });

  describe("resolveSettled()", () => {
    const address = "cf://server.invalid/did:key:profile/~root";
    const missing = { kind: "notFound" } as const;

    it("resolves an address once its space is available", async () => {
      using time = new FakeTime();
      const found = {
        kind: "found",
        target: { kind: "instance", lineage: "05", plan: "06" },
        space: "07",
        entity: "08",
        canonical: address,
      } as const;
      const waking = { kind: "unavailable", retryAfterMs: 30 } as const;
      const { ask, requests } = server<string, typeof found | typeof waking>(
        waking,
        found,
      );
      const target = resolveSettled({ resolve: ask }, address);
      expect(await elapse(time, target)).toBe(found);
      expect(requests).toEqual([
        { at: 0, request: address },
        { at: 30, request: address },
      ]);
    });

    it("asks again while the server is too busy, then reports that", async () => {
      using time = new FakeTime();
      const busy = new DirectoryBusy();
      let requests = 0;
      const resolve = () =>
        ++requests < 3 ? Promise.reject(busy) : Promise.resolve(missing);
      const target = resolveSettled({ resolve }, address);
      expect(await elapse(time, target)).toBe(missing);
      expect(requests).toBe(3);

      const refuse = () => Promise.reject(busy);
      const failed = resolveSettled({ resolve: refuse }, address, 1_000)
        .catch((error) => error);
      expect(await elapse(time, failed)).toBe(busy);
    });

    it("passes on any other failure after one attempt", async () => {
      let requests = 0;
      const resolve = () => {
        requests++;
        return Promise.reject(new Error("Request refused"));
      };
      await expect(resolveSettled({ resolve }, address)).rejects.toThrow(
        "Request refused",
      );
      expect(requests).toBe(1);
    });

    it("returns a missing address after one attempt", async () => {
      const { ask, requests } = server<string, typeof missing>(missing);
      expect(await resolveSettled({ resolve: ask }, address)).toBe(missing);
      expect(requests.length).toBe(1);
    });
  });

  describe("lookupSettled()", () => {
    it("counts the budget from the first busy answer", async () => {
      using time = new FakeTime();
      let requests = 0;
      const ask = async () => {
        if (++requests > 1) return "answer";
        // The server works on the first request for longer than the budget.
        await new Promise((resolve) => setTimeout(resolve, 5_000));
        throw new DirectoryBusy();
      };
      expect(await elapse(time, lookupSettled(ask, 1_000))).toBe("answer");
      expect(requests).toBe(2);
    });
  });

  describe("describeSettled()", () => {
    const instance = "03".repeat(32);
    const busy = new DirectoryBusy();

    it("asks again while the server is too busy, then reports that", async () => {
      using time = new FakeTime();
      const description: Described = {
        kind: "described",
        seq: 1n,
        requestId: 1,
        lineage: "05",
        planHash: "06",
        exports: [],
      };
      const asked: (string | undefined)[] = [];
      const describe = (instance?: string) => {
        asked.push(instance);
        return asked.length < 3
          ? Promise.reject(busy)
          : Promise.resolve(description);
      };
      const answer = describeSettled({ describe }, instance);
      expect(await elapse(time, answer)).toBe(description);
      expect(asked).toEqual([instance, instance, instance]);

      const refuse = () => Promise.reject(busy);
      const failed = describeSettled({ describe: refuse }, instance, 1_000)
        .catch((error) => error);
      expect(await elapse(time, failed)).toBe(busy);
    });

    it("passes on a refusal after one attempt", async () => {
      let requests = 0;
      const describe = () => {
        requests++;
        return Promise.reject(new Error("Request refused"));
      };
      await expect(describeSettled({ describe }, instance)).rejects.toThrow(
        "Request refused",
      );
      expect(requests).toBe(1);
    });
  });
});
