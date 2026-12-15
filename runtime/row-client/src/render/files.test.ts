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
import type { FileLocation } from "./files.ts";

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
});
