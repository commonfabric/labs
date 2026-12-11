import { assert, assertEquals } from "@std/assert";
import { describe, it } from "@commonfabric/test-support/test";
import { fromFileUrl } from "@std/path";
import { deriveAppendCollections } from "../src/collections.ts";
import { compilePattern } from "../src/compile.ts";

const fixture = new URL("../../../row-patterns/playable/", import.meta.url);

describe("deriveAppendCollections", () => {
  it("derives stored message order from source without changing the plan", () => {
    const compiled = compilePattern(
      fromFileUrl(new URL("fabrichat.tsx", fixture)),
    );
    assert(compiled.ok, JSON.stringify(compiled));
    assertEquals(deriveAppendCollections(compiled.plan), {
      messages: { orderField: "sequence" },
    });
    assertEquals(compiled.collections, {
      messages: { orderField: "sequence", parentField: "replyTo" },
    });
    const altered = structuredClone(compiled.plan);
    altered.events.reply.push({
      op: "delete",
      table: "messages",
      key: "legacy",
    });
    assertEquals(deriveAppendCollections(altered), {});
  });

  it("keeps mutable vote rows and numbered topics outside the append contract", () => {
    for (const file of ["lunch_poll.tsx", "topics.tsx", "home.tsx"]) {
      const compiled = compilePattern(fromFileUrl(new URL(file, fixture)));
      assert(compiled.ok, JSON.stringify(compiled));
      assertEquals(deriveAppendCollections(compiled.plan), {});
    }
  });
});
