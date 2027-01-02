import { expect } from "@std/expect";

import { sha256 } from "@commonfabric/content-hash";
import { describe, it } from "@commonfabric/test-support/test";

import { SessionRetention } from "./retention.ts";

describe("retention", () => {
  it("drops each space's rows and positions together on generation or principal changes", () => {
    const cache = new SessionRetention();
    const positions = { space: 4n, generation: 2n, user: 3n };
    const rows = Uint8Array.of(1);
    const image = { positions, rows, role: "reader", refusal: "denied" };
    cache.begin("first");
    for (const space of ["one", "two"]) {
      for (const key of ["a", "b"]) cache.remember(space, key, image);
    }
    cache.begin("first");
    expect(cache.resume("one", "a", positions)).toEqual({ rows, positions });
    expect(cache.resume("one", "a", { ...positions, generation: 3n }))
      .toBeUndefined();
    expect(cache.resume("one", "b", positions)).toBeUndefined();
    expect(cache.resume("two", "a", positions)).toEqual({ rows, positions });
    cache.begin("second");
    expect(cache.resume("two", "a", positions)).toBeUndefined();
    cache.begin("first");
    expect(cache.resume("two", "b", positions)).toBeUndefined();
  });

  it("retains only verified bytes by content hash across a history change", () => {
    const cache = new SessionRetention();
    const bytes = Uint8Array.of(1, 2);
    const hash = sha256(bytes).toHex();
    cache.begin("first");
    cache.keep(hash, bytes);
    const positions = { space: 7n, generation: 3n };
    cache.remember("space", "view", { rows: bytes, positions });
    bytes.fill(3);
    expect(() => cache.keep(hash, bytes)).toThrow("digest");
    // Only the generation names a history, so a smaller position is no change.
    expect(cache.resume("space", "view", { ...positions, space: 5n }))
      .toBeDefined();
    expect(cache.resume("space", "view", { ...positions, generation: 4n }))
      .toBeUndefined();
    cache.begin("second");
    cache.content(hash)!.fill(4);
    expect(cache.content(hash)).toEqual(Uint8Array.of(1, 2));
  });
});
