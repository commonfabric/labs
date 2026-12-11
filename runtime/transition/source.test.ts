import { assertEquals } from "@std/assert";
import { openSpace } from "@commonfabric/state-inspector";
import { describe, it } from "@commonfabric/test-support/test";
import { readCarrySource } from "./source.ts";
import { map, seed } from "./test/fixture.ts";

describe("compiled row transition source", () => {
  it("selects current authored fields by pinned pattern and schema, with explicit public labels on piece and value", async () => {
    const dir = await Deno.makeTempDir();
    try {
      await seed(dir + "/original.sqlite");
      await Deno.copyFile(dir + "/original.sqlite", dir + "/copy.sqlite");
      const before = await Deno.readFile(dir + "/original.sqlite");
      const db = openSpace(dir + "/copy.sqlite");
      try {
        const { candidates, omissions } = readCarrySource(db, map);
        assertEquals(
          candidates.map((c) => [c.source, c.args, c.omittedFields]),
          [
            ["piece/plain", {
              title: "plain",
              body: '{"/":"an ordinary string"}',
            }, ["comments"]],
          ],
        );
        assertEquals(
          new Set(
            omissions.filter((o) => o.source.startsWith("piece/")).map((o) =>
              o.source
            ),
          ),
          new Set(
            [
              "unlabeled",
              "protected",
              "unlisted",
              "wrong-schema",
              "unlabeled-piece",
              "linked-title",
            ].map((k) => "piece/" + k),
          ),
        );
        assertEquals(await Deno.readFile(dir + "/original.sqlite"), before);
        assertEquals(await Deno.readFile(dir + "/copy.sqlite"), before);
      } finally {
        db.close();
      }
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  });
});
