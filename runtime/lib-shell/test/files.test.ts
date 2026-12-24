import { expect } from "@std/expect";

import { afterEach, describe, it } from "@commonfabric/test-support/test";

import { currentFileSession } from "../src/row/files.ts";

const realFetch = globalThis.fetch;

describe("files", () => {
  afterEach(() => {
    globalThis.fetch = realFetch;
  });

  it("sends each request with the token of the session at that time", async () => {
    const sent: { path: string; token: string | null }[] = [];
    globalThis.fetch = (input, init) => {
      sent.push({
        path: new URL(String(input)).pathname,
        token: new Headers(init?.headers).get("Authorization"),
      });
      return Promise.resolve(new Response(null, { status: 403 }));
    };
    let token = "first";
    const files = currentFileSession(
      new URL("https://rows.example"),
      () => token,
      "02".repeat(32),
      "03".repeat(32),
    );
    const { signal } = new AbortController();

    const refused = "Upload is not permitted.";
    expect(await files.upload(new File(["loaf"], "loaf.png"), signal))
      .toBe(refused);
    token = "second";
    expect(await files.add("https://bread.example/loaf.png", signal))
      .toBe(refused);
    token = "third";
    await expect(files.read({ view: 1, row: "04", column: 0 }, signal))
      .rejects.toThrow("File unavailable");

    expect(sent).toEqual([
      { path: "/api/upload", token: "Bearer first" },
      { path: "/api/upload/address", token: "Bearer second" },
      { path: "/api/fetch", token: "Bearer third" },
    ]);
  });
});
