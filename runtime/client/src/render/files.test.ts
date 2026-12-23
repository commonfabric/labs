import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  element,
  fixture,
  insert,
  key,
  listNode,
  mount,
  setHole,
  template,
} from "../../test/fixtures.ts";
import { type FileLocation, fileSession } from "./files.ts";

const file = {
  kind: "blob",
  hash: "11".repeat(32),
  space: "22".repeat(32),
  mediaType: "image/png",
  size: 10n,
};

describe("file sources", () => {
  it("refuses navigable destinations and bare hashes", () => {
    const { renderer } = fixture();
    renderer.registerTemplate(
      key(1),
      template(
        element("div", [
          element("a", [], [["href", { kind: "Hole", hole: 0 }]]),
          element("img", [], [["src", { kind: "Hole", hole: 1 }]]),
        ]),
        [{ kind: "BlobSource" }, { kind: "BlobSource" }],
      ),
    );
    expect(
      renderer.apply([
        mount(1, 1),
        setHole(1, 0, file),
        setHole(1, 1, file.hash),
      ]).map((issue) => issue.kind),
    ).toEqual(["sink-violation", "sink-violation"]);
    renderer.dispose();
  });

  it("reads by view, list row and column, and cancels a retired source", async () => {
    const started = Promise.withResolvers<
      { location: FileLocation; signal: AbortSignal }
    >();
    const result = Promise.withResolvers<Blob>();
    const { renderer, root } = fixture({
      files: {
        upload: () => {
          throw new Error("Unexpected upload");
        },
        read(location, signal) {
          started.resolve({ location, signal });
          return result.promise;
        },
      },
    });
    renderer.registerTemplate(key(1), template(listNode));
    renderer.registerTemplate(
      key(2),
      template(element("img", [], [["src", { kind: "Hole", hole: 0 }]]), [{
        kind: "BlobSource",
      }]),
    );
    const row = "33".repeat(32);
    const [stage, place] = insert({ instance: 1, list: 0 }, 2, row);
    expect(renderer.apply([mount(1, 1), stage, setHole(2, 0, file), place]))
      .toEqual([]);
    const { location, signal } = await started.promise;
    expect(location).toEqual({ view: 1, row, column: 0 });
    expect(signal.aborted).toBe(false);
    renderer.apply([setHole(2, 0, undefined)]);
    expect(signal.aborted).toBe(true);
    result.resolve(new Blob([new Uint8Array(10)], { type: file.mediaType }));
    await result.promise;
    expect(root.elements("img")[0].getAttribute("src")).toBeNull();
    renderer.dispose();
  });

  describe("fileSession()", () => {
    /** Answers each request with the next response, and counts the requests. */
    function session(...responses: Response[]) {
      const bodies: unknown[] = [];
      const original = globalThis.fetch;
      globalThis.fetch = (_url, init) => {
        init?.signal?.throwIfAborted();
        bodies.push(JSON.parse(String(init?.body)));
        const response = responses.shift();
        if (!response) throw new Error("Unexpected request");
        return Promise.resolve(response);
      };
      return {
        files: fileSession(
          new URL("http://host"),
          "token",
          "space",
          "instance",
        ),
        bodies,
        [Symbol.dispose]: () => {
          globalThis.fetch = original;
        },
      };
    }

    const location = { view: 1, row: "33".repeat(32), column: 0 };
    const busy = (seconds: string) =>
      new Response(null, { status: 503, headers: { "Retry-After": seconds } });

    it("repeats a request that the server cannot decide yet", async () => {
      using stub = session(busy("0"), busy("0"), new Response("picture"));
      const file = await stub.files.read(
        location,
        new AbortController().signal,
      );
      expect(await file.text()).toBe("picture");
      const body = { space: "space", instance: "instance", ...location };
      expect(stub.bodies).toEqual([body, body, body]);
    });

    it("does not repeat a refused request", async () => {
      using stub = session(new Response(null, { status: 404 }));
      await expect(stub.files.read(location, new AbortController().signal))
        .rejects.toThrow("File unavailable");
      expect(stub.bodies.length).toBe(1);
    });

    it("gives up after a limited number of repeats", async () => {
      using stub = session(...Array.from({ length: 10 }, () => busy("0")));
      await expect(stub.files.read(location, new AbortController().signal))
        .rejects.toThrow("File unavailable");
      expect(stub.bodies.length).toBe(6);
    });

    it("stops waiting when its source is retired", async () => {
      using stub = session(busy("3600"));
      const controller = new AbortController();
      const read = stub.files.read(location, controller.signal);
      controller.abort(new Error("retired"));
      await expect(read).rejects.toThrow("retired");
      expect(stub.bodies.length).toBe(1);
    });
  });
});
