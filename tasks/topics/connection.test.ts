import { expect } from "@std/expect";
import { FakeTime } from "@std/testing/time";

import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import type { Board } from "./board.ts";
import { Connection, reconnection } from "./connection.ts";
import { CfFailure } from "./session.ts";

type Reply = { status: string };

const board: Board = {
  address: "cf://localhost:8090/did:peer:example/cfrow1:0",
  viewer: "did:key:alice",
  env: {},
  scope: "Alice",
  path: "/board",
};

function closing(reason: string, retry_after_ms?: number) {
  return new CfFailure({ status: "closing", reason, retry_after_ms });
}

const unreachable = new CfFailure({
  status: "unreachable",
  message: "Connection refused",
});

/** What wakes a test waiting for the connection. */
let wake = Promise.withResolvers<void>();

/** Waits until `ready` holds, asking again each time a session is used. */
async function until(ready: () => boolean) {
  while (!ready()) {
    await wake.promise;
    wake = Promise.withResolvers();
  }
}

/** One session, whose follows and requests the test answers. */
class FakeSession {
  readonly board = board;
  follows: {
    view: string;
    after?: string;
    controller: ReadableStreamDefaultController<Reply>;
  }[] = [];
  reads: PromiseWithResolvers<Reply>[] = [];
  connects: PromiseWithResolvers<void>[] = [];
  requests: PromiseWithResolvers<Reply>[] = [];
  closed = false;

  follow(view: string, _value?: unknown, signal?: AbortSignal, after?: string) {
    return new ReadableStream<Reply>({
      start: (controller) => {
        if (signal?.aborted) return controller.close();
        this.follows.push({ view, after, controller });
        wake.resolve();
        signal?.addEventListener("abort", () => controller.close());
      },
    });
  }
  read() {
    const reply = Promise.withResolvers<Reply>();
    this.reads.push(reply);
    wake.resolve();
    return reply.promise;
  }
  connected() {
    const connected = Promise.withResolvers<void>();
    this.connects.push(connected);
    wake.resolve();
    return connected.promise;
  }
  request() {
    const reply = Promise.withResolvers<Reply>();
    this.requests.push(reply);
    wake.resolve();
    return reply.promise;
  }
  [Symbol.asyncDispose]() {
    this.closed = true;
    return Promise.resolve();
  }
}

describe("connection", () => {
  describe("reconnection()", () => {
    /** The range of waits chosen, from the least to the most random. */
    function range(...args: Parameters<typeof reconnection>) {
      const random = Math.random;
      try {
        return [0, 1].map((roll) => {
          Math.random = () => roll;
          return reconnection(...args);
        });
      } finally {
        Math.random = random;
      }
    }

    it("doubles the range it chooses from with each attempt, up to a minute", () => {
      expect(range(closing("restart"), true, 0)).toEqual([500, 1000]);
      expect(range(closing("expired"), true, 3)).toEqual([4000, 8000]);
      expect(range(unreachable, true, 5)).toEqual([16_000, 32_000]);
      expect(range(unreachable, true, 6)).toEqual([30_000, 60_000]);
      expect(range(unreachable, true, 5000)).toEqual([30_000, 60_000]);
    });
    it("adds the wait the server asks for", () => {
      expect(range(closing("restart", 2000), false, 0)).toEqual([2500, 3000]);
      const unavailable = new CfFailure({
        status: "refused",
        reason: "unavailable",
        retry_after_ms: 1000,
      });
      expect(range(unavailable, false, 0)).toEqual([1500, 2000]);
    });
    it("retries an unreachable server only once following has started", () => {
      expect(reconnection(unreachable, true, 0)).toBeDefined();
      expect(reconnection(unreachable, false, 0)).toBeUndefined();
    });
    it("does not retry a failure that a new connection cannot fix", () => {
      for (
        const error of [
          closing("features"),
          closing("authority"),
          new CfFailure({ status: "refused", reason: "authentication" }),
          new CfFailure({ status: "usage", message: "Expected a string" }),
          new Error("Missing Topic."),
        ]
      ) expect(reconnection(error, true, 1)).toBeUndefined();
    });
  });

  describe("Connection", () => {
    let time: FakeTime;
    let sessions: FakeSession[];
    let reports: (string | undefined)[];
    let connection: Connection;

    beforeEach(() => {
      time = new FakeTime();
      sessions = [];
      reports = [];
      connection = new Connection(
        () => {
          const session = new FakeSession();
          sessions.push(session);
          return session;
        },
        (problem) => {
          reports.push(problem);
          wake.resolve();
        },
      );
    });

    afterEach(async () => {
      await connection[Symbol.asyncDispose]();
      time.restore();
    });

    /** Collects what following `view` gives, and what ends it. */
    function followed(view: string, signal?: AbortSignal, after?: string) {
      const result: { got: string[]; end?: unknown } = { got: [] };
      (async () => {
        for await (
          const reply of connection.follow(view, undefined, signal, after)
        ) {
          result.got.push(reply.status);
          wake.resolve();
        }
        result.end = "done";
      })().catch((error) => result.end = error).finally(() => wake.resolve());
      return result;
    }

    it("starts every follow again on one new session, and says when it is back", async () => {
      const list = followed("activity", undefined, "row");
      const topic = followed("detail");
      await until(() => sessions[0].follows.length === 2);
      for (const { controller } of sessions[0].follows) {
        controller.enqueue({ status: "first" });
      }
      await until(() => list.got.length === 1 && topic.got.length === 1);
      expect(reports).toEqual([]);

      for (const { controller } of sessions[0].follows) {
        controller.error(closing("restart"));
      }
      await until(() => reports.length === 1);
      await time.tickAsync(499);
      expect(sessions.length).toBe(1);
      expect(sessions[0].closed).toBe(true);
      expect(reports.length).toBe(1);
      expect(reports[0]).toMatch(/\(restart\)\. Reconnecting in \d\.\d s\.$/);

      await time.tickAsync(501);
      expect(sessions.length).toBe(2);
      await until(() => sessions[1].follows.length === 2);
      expect(sessions[1].follows.map(({ view, after }) => [view, after]))
        .toEqual([["activity", "row"], ["detail", undefined]]);
      expect(reports.length).toBe(1);

      sessions[1].follows[0].controller.enqueue({ status: "first" });
      sessions[1].follows[1].controller.enqueue({ status: "first" });
      await until(() => list.got.length === 2 && topic.got.length === 2);
      expect(reports.slice(1)).toEqual([undefined]);
      expect(list).toEqual({ got: ["first", "first"] });
      expect(topic).toEqual({ got: ["first", "first"] });
    });

    it("waits longer after each failed connection, and starts over once the board answers", async () => {
      const list = followed("activity");
      for (const longest of [1000, 2000, 4000]) {
        const n = sessions.length;
        await until(() => sessions[n - 1].follows.length === 1);
        sessions[n - 1].follows[0].controller.error(unreachable);
        await until(() => reports.length === n);
        await time.tickAsync(longest / 2 - 1);
        expect(sessions.length).toBe(n);
        await time.tickAsync(longest / 2 + 1);
        expect(sessions.length).toBe(n + 1);
      }
      await until(() => sessions[3].follows.length === 1);
      sessions[3].follows[0].controller.enqueue({ status: "first" });
      await until(() => list.got.length === 1);
      sessions[3].follows[0].controller.error(unreachable);
      await until(() => reports.length === 5);
      await time.tickAsync(1000);
      expect(sessions.length).toBe(5);
    });

    it("ends only the follow that a new connection cannot help", async () => {
      const missing = new CfFailure({ status: "not-found" });
      const gone = followed("detail");
      const list = followed("activity");
      await until(() => sessions[0].follows.length === 2);
      sessions[0].follows[0].controller.error(missing);
      sessions[0].follows[1].controller.enqueue({ status: "first" });
      await until(() => gone.end !== undefined && list.got.length === 1);
      await time.tickAsync(120_000);
      expect(gone.end).toBe(missing);
      expect(list).toEqual({ got: ["first"] });
      expect(sessions.length).toBe(1);
      expect(reports).toEqual([]);
    });

    it("makes a read again, but sends any other request only once", async () => {
      const read = connection.read("detail");
      const failed = connection.request({ op: "call" }).catch((e) => e);
      await until(() => sessions[0].connects.length === 1);
      sessions[0].connects[0].resolve();
      await until(() =>
        sessions[0].reads.length === 1 && sessions[0].requests.length === 1
      );
      sessions[0].reads[0].reject(unreachable);
      sessions[0].requests[0].reject(unreachable);
      expect(await failed).toBe(unreachable);

      // One made meanwhile is not sent on a session that never connects.
      const later = connection.request({ op: "call" });
      await time.tickAsync(1000);
      expect(sessions.length).toBe(2);
      await until(() =>
        sessions[1].reads.length === 1 && sessions[1].connects.length === 1
      );
      sessions[1].connects[0].reject(unreachable);
      sessions[1].reads[0].reject(unreachable);
      await until(() => reports.length === 2);
      await time.tickAsync(2000);
      expect(sessions.length).toBe(3);
      await until(() =>
        sessions[2].reads.length === 1 && sessions[2].connects.length === 1
      );
      sessions[2].connects[0].resolve();
      await until(() => sessions[2].requests.length === 1);
      expect(sessions.map(({ requests }) => requests.length)).toEqual([
        1,
        0,
        1,
      ]);
      expect(reports.length).toBe(2);
      sessions[2].requests[0].resolve({ status: "committed" });
      expect(await later).toEqual({ status: "committed" });
      expect(reports.slice(2)).toEqual([undefined]);
      sessions[2].reads[0].resolve({ status: "first" });
      expect(await read).toEqual({ status: "first" });
    });

    it("goes on from the new session when an older one fails late", async () => {
      expect(connection.board).toBe(board);
      const first = connection.read("activity");
      const second = connection.read("detail");
      await until(() => sessions[0].reads.length === 2);
      sessions[0].reads[0].reject(unreachable);
      await until(() => reports.length === 1);
      await time.tickAsync(1000);
      await until(() => sessions[1]?.reads.length === 1);
      sessions[0].reads[1].reject(unreachable);
      await until(() => sessions[1].reads.length === 2);
      for (const read of sessions[1].reads) read.resolve({ status: "first" });
      expect(await first).toEqual({ status: "first" });
      expect(await second).toEqual({ status: "first" });
      expect(sessions.length).toBe(2);
      expect(reports.length).toBe(2);
    });

    it("starts a few follows at a time", async () => {
      const abort = new AbortController();
      const all = Array.from(
        { length: 10 },
        () => followed("detail", abort.signal),
      );
      await until(() => sessions[0].follows.length === 8);
      await time.tickAsync(120_000);
      expect(sessions[0].follows.length).toBe(8);
      sessions[0].follows[0].controller.enqueue({ status: "first" });
      await until(() => sessions[0].follows.length === 9);
      abort.abort();
      await until(() => all.every(({ end }) => end !== undefined));
      expect(all.map(({ end }) => end)).toEqual(Array(10).fill("done"));
    });

    it("opens no session once closed", async () => {
      followed("activity");
      await until(() => sessions[0].follows.length === 1);
      sessions[0].follows[0].controller.error(unreachable);
      await until(() => reports.length === 1);
      await connection[Symbol.asyncDispose]();
      await time.tickAsync(120_000);
      expect(sessions.length).toBe(1);
    });

    it("gives a failure that comes once closed, without reporting it", async () => {
      const read = connection.read("detail").catch((error) => error);
      await until(() => sessions[0].reads.length === 1);
      await connection[Symbol.asyncDispose]();
      sessions[0].reads[0].reject(unreachable);
      expect(await read).toBe(unreachable);
      expect(reports).toEqual([]);
    });
  });
});
