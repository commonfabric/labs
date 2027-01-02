import { expect } from "@std/expect";
import { stub } from "@std/testing/mock";
import { FakeTime } from "@std/testing/time";

import { describe, it } from "@commonfabric/test-support/test";

import { fileSession } from "../src/render/files.ts";

const unavailable = (seconds = 1) =>
  new Response(null, {
    status: 503,
    headers: { "Retry-After": String(seconds) },
  });

const picture = { space: "space", hash: "hash", mediaType: "image/png" };

/** Reads one file from a server that gives these replies in order. */
function read(
  replies: Response[],
  signal = new AbortController().signal,
  token = () => "token",
  takesNames = () => true,
) {
  const server = stub(
    globalThis,
    "fetch",
    (_url: string | URL | Request, _init?: RequestInit) =>
      Promise.resolve(replies.shift() ?? unavailable()),
  );
  const session = fileSession(
    new URL("http://localhost/"),
    token,
    "space",
    "instance",
    takesNames,
  );
  const result = session
    .read({ view: 0, row: "row", column: 0, file: picture }, signal)
    .then((file) => file.text(), (error) => error);
  return { result, server };
}

describe("fileSession", () => {
  it("reports a storage failure for a picked file and a downloaded picture", async () => {
    using _server = stub(
      globalThis,
      "fetch",
      () => Promise.resolve(new Response(null, { status: 500 })),
    );
    const session = fileSession(
      new URL("http://localhost/"),
      () => "token",
      "space",
      "instance",
      () => true,
    );
    const { signal } = new AbortController();
    const message = "The server could not store the file.";
    expect(await session.upload(new File(["photo"], "photo.png"), signal)).toBe(
      message,
    );
    expect(await session.add("https://example.org/photo.png", signal)).toBe(
      message,
    );
  });

  it("asks again after the time that an unavailable server names", async () => {
    using time = new FakeTime();
    const { result, server } = read([unavailable(30), new Response("picture")]);
    using _server = server;
    await time.tickAsync(29_999);
    expect(server.calls.length).toBe(1);
    await time.tickAsync(1);
    expect(await result).toBe("picture");
    expect(server.calls.length).toBe(2);
  });

  it("names the file only to a server that looks for it", async () => {
    using time = new FakeTime();
    let named = false;
    const { result, server } = read(
      [unavailable(), new Response("picture")],
      undefined,
      undefined,
      () => named,
    );
    using _server = server;
    await time.tickAsync(0);
    // The view can move to a session of another server.
    named = true;
    await time.tickAsync(1000);
    expect(await result).toBe("picture");
    const asked = server.calls.map(({ args: [, init] }) =>
      JSON.parse(String(init?.body))
    );
    const place = {
      space: "space",
      instance: "instance",
      view: 0,
      row: "row",
      column: 0,
    };
    expect(asked).toEqual([place, { ...place, file: picture }]);
  });

  it("repeats a read with the token of the session at that time", async () => {
    using time = new FakeTime();
    let token = "first";
    const { result, server } = read(
      [unavailable(), new Response("picture")],
      undefined,
      () => token,
    );
    using _server = server;
    await time.tickAsync(0);
    token = "second";
    await time.tickAsync(1000);
    expect(await result).toBe("picture");
    expect(
      server.calls.map(({ args: [, init] }) =>
        new Headers(init?.headers).get("Authorization")
      ),
    ).toEqual(["Bearer first", "Bearer second"]);
  });

  it("waits longer each time and gives up after a minute", async () => {
    using time = new FakeTime();
    const { result, server } = read([]);
    using _server = server;
    const counts: number[] = [];
    for (const seconds of [0, 1, 2, 4, 8, 16, 32]) {
      await time.tickAsync(seconds * 1000);
      counts.push(server.calls.length);
    }
    expect(counts).toEqual([1, 2, 3, 4, 5, 6, 7]);
    expect(await result).toBeInstanceOf(Error);
    expect(server.calls.length).toBe(7);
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
