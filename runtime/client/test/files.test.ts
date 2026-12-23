import { expect } from "@std/expect";
import { stub } from "@std/testing/mock";
import { FakeTime } from "@std/testing/time";

import { describe, it } from "@commonfabric/test-support/test";

import { fileSession } from "../src/render/files.ts";

const unavailable = () =>
  new Response(null, { status: 503, headers: { "Retry-After": "1" } });

/** Reads one file from a server that gives these replies in order. */
function read(replies: Response[], signal = new AbortController().signal) {
  const server = stub(
    globalThis,
    "fetch",
    () => Promise.resolve(replies.shift() ?? unavailable()),
  );
  const session = fileSession(
    new URL("http://localhost/"),
    "token",
    "space",
    "instance",
  );
  const result = session
    .read({ view: 0, row: "row", column: 0 }, signal)
    .then((file) => file.text(), (error) => error);
  return { result, server };
}

describe("fileSession", () => {
  it("asks again after the time that an unavailable server names", async () => {
    using time = new FakeTime();
    const { result, server } = read([unavailable(), new Response("picture")]);
    using _server = server;
    await time.tickAsync(999);
    expect(server.calls.length).toBe(1);
    await time.tickAsync(1);
    expect(await result).toBe("picture");
    expect(server.calls.length).toBe(2);
  });

  it("gives up while the server stays unavailable", async () => {
    using time = new FakeTime();
    const { result, server } = read([]);
    using _server = server;
    for (let second = 0; second < 10; second++) await time.tickAsync(1000);
    expect(await result).toBeInstanceOf(Error);
    expect(server.calls.length).toBe(5);
  });

  for (const status of [404, 503]) {
    it(`does not repeat a read after ${status} without a time to wait`, async () => {
      const { result, server } = read([new Response(null, { status })]);
      using _server = server;
      expect(await result).toBeInstanceOf(Error);
      expect(server.calls.length).toBe(1);
    });
  }

  it("stops waiting when the element is retired", async () => {
    using time = new FakeTime();
    const controller = new AbortController();
    const { result, server } = read([], controller.signal);
    using _server = server;
    await time.tickAsync(1);
    controller.abort();
    expect((await result).name).toBe("AbortError");
    await time.tickAsync(60_000);
    expect(server.calls.length).toBe(1);
  });
});
