import { expect } from "@std/expect";
import { FakeTime } from "@std/testing/time";

import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import { LatestEvent, QUIET_MS, REOPEN_MS } from "../latest-event.ts";
import { FakeEventStream } from "./fake-event-stream.ts";

describe("LatestEvent", () => {
  let time: FakeTime;
  let server: FakeEventStream;
  let changes: PromiseWithResolvers<void>;
  let latest: LatestEvent;

  beforeEach(() => {
    time = new FakeTime();
    server = new FakeEventStream();
    changes = Promise.withResolvers();
    latest = new LatestEvent(server.open, () => {
      changes.resolve();
      changes = Promise.withResolvers();
    });
  });

  afterEach(() => {
    latest.close();
    time.restore();
  });

  /** Does `act`, and resolves once `data` or `problem` has changed. */
  const changed = (act: () => void): Promise<void> => {
    const { promise } = changes;
    act();
    return promise;
  };

  /** Opens another connection, once that is allowed. */
  const reopen = () => {
    time.tick(REOPEN_MS);
    latest.follow();
  };

  /** Opens a connection that has carried the event `data`. */
  const heard = async (data: string) => {
    reopen();
    server.latest.accept();
    await changed(() => server.latest.send(`data: ${data}\n\n`));
  };

  it("has neither data nor a problem until a connection says something", () => {
    expect(server.connections).toHaveLength(0);
    latest.follow();
    expect(server.connections).toHaveLength(1);
    expect([latest.data, latest.problem]).toEqual([undefined, undefined]);
  });

  it("holds the newest event of one connection", async () => {
    await heard("one");
    expect(latest.data).toBe("one");
    await changed(() => server.latest.send("data: two\n\n"));
    expect([latest.data, latest.problem]).toEqual(["two", undefined]);
    latest.follow();
    expect(server.connections).toHaveLength(1);
  });

  it("reads events however their lines end and wherever they are cut", async () => {
    await heard("one");
    for (
      const cut of ["data: a\r", "\ndata:b\r\n", ": a comment\n", "id: 4\r\r"]
    ) {
      expect(latest.data).toBe("one");
      server.latest.send(cut);
    }
    await changed(() => server.latest.send("data: next\n\n"));
    expect(latest.data).toBe("a\nb");
    await changes.promise;
    expect(latest.data).toBe("next");
  });

  for (
    const [what, act, problem] of [
      ["is refused", () => server.latest.refuse(403), "HTTP 403"],
      [
        "cannot be opened",
        () => server.latest.fail("unreachable"),
        "unreachable",
      ],
      ["ends without an event", () => {
        server.latest.accept();
        server.latest.end();
      }, "the stream ended"],
    ] as const
  ) {
    it(`reports a connection that ${what}, and opens another only when asked`, async () => {
      latest.follow();
      await changed(act);
      expect(latest.problem).toContain(problem);
      expect(latest.data).toBeUndefined();
      expect(server.connections).toHaveLength(1);
      await heard("back");
      expect([latest.data, latest.problem]).toEqual(["back", undefined]);
      expect(server.connections).toHaveLength(2);
    });
  }

  it("says once that the same thing is wrong", async () => {
    latest.follow();
    await changed(() => server.latest.refuse(403));
    const next = changes.promise.then(() => latest.problem);
    reopen();
    server.latest.refuse(403);
    await time.runMicrotasks();
    reopen();
    server.latest.refuse(500);
    expect(await next).toBe("HTTP 500");
  });

  for (
    const [what, act] of [
      ["ends after every event", () => {
        server.latest.accept();
        server.latest.send(`data: ${server.connections.length}\n\n`);
        server.latest.end();
      }],
      ["fails in a new way every time", () => {
        server.latest.fail(`failure ${server.connections.length}`);
      }],
    ] as const
  ) {
    it(`does not open a stream that ${what} again at once, though told to on every change`, async () => {
      using eager = new DisposableStack();
      const events = new LatestEvent(server.open, () => events.follow());
      eager.defer(() => events.close());
      events.follow();
      for (const opened of [1, 2, 3]) {
        act();
        await time.runMicrotasks();
        events.follow();
        expect(server.connections).toHaveLength(opened);
        time.tick(REOPEN_MS);
        events.follow();
        expect(server.connections).toHaveLength(opened + 1);
      }
    });
  }

  it("keeps its data over an end, until the next connection fails", async () => {
    await heard("one");
    server.latest.end();
    await time.runMicrotasks();
    expect(server.connections).toHaveLength(1);
    expect(latest.data).toBe("one");
    reopen();
    expect(server.connections).toHaveLength(2);
    await changed(() => server.latest.refuse(502));
    expect([latest.data, latest.problem]).toEqual([undefined, "HTTP 502"]);
  });

  it("drops the data of a connection that falls silent, and opens another", async () => {
    await heard("one");
    const first = server.latest;
    time.tick(QUIET_MS);
    latest.follow();
    expect(first.signal.aborted).toBe(true);
    expect([latest.data, latest.problem]).toEqual([undefined, "timed out"]);
    expect(server.connections).toHaveLength(2);
  });

  it("drops data that a new connection has not renewed in time", async () => {
    await heard("one");
    time.tick(QUIET_MS - REOPEN_MS);
    server.latest.end();
    await time.runMicrotasks();
    latest.follow();
    expect(server.connections).toHaveLength(2);
    expect(latest.data).toBe("one");
    reopen();
    expect([latest.data, latest.problem]).toEqual([undefined, "timed out"]);
    // The connection that replaces it is given its whole time.
    time.tick(QUIET_MS - 1);
    latest.follow();
    expect(server.connections).toHaveLength(3);
  });

  it("gives up on a connection that carries comments and no event", async () => {
    await heard("one");
    server.latest.end();
    await time.runMicrotasks();
    reopen();
    server.latest.accept();
    server.latest.send(": still here\n\n");
    await time.runMicrotasks();
    time.tick(QUIET_MS);
    latest.follow();
    expect([latest.data, latest.problem]).toEqual([undefined, "timed out"]);
  });

  it("keeps a connection that carries only comments after its event", async () => {
    await heard("one");
    time.tick(QUIET_MS - 1);
    server.latest.send(": still here\n");
    await time.runMicrotasks();
    time.tick(QUIET_MS - 1);
    latest.follow();
    expect(server.connections).toHaveLength(1);
    expect(latest.data).toBe("one");
  });

  it("takes in nothing more once closed, even what has arrived", async () => {
    const closing = new LatestEvent(server.open, () => closing.close());
    closing.follow();
    server.latest.accept();
    server.latest.send("data: one\n\ndata: two\n\n");
    await time.runMicrotasks();
    expect(closing.data).toBe("one");
  });

  it("opens nothing more once closed", async () => {
    await heard("one");
    latest.follow();
    latest.close();
    expect(server.latest.signal.aborted).toBe(true);
    await time.runMicrotasks();
    expect(server.connections).toHaveLength(1);
  });
});
