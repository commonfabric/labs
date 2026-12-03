/** Unit coverage for the snapshot-reading half of the Topics export/restore
 * vocabulary. It sits apart from `topics-rehearsal-lib.test.ts` for the same
 * reason its subject does: importing it costs `--allow-ffi`, and keeping that
 * out of the shared lib's test file makes the boundary visible where someone
 * would otherwise reintroduce it. */

import { Database } from "@db/sqlite";
import { expect } from "@std/expect";

import { FabricLink } from "@commonfabric/data-model/fabric-instances";
import { openSpace } from "@commonfabric/state-inspector";
import { describe, it } from "@commonfabric/test-support/test";

import { aclSpacesOf, argumentIdOf } from "./topics-snapshot-lib.ts";

/**
 * What {@link aclSpacesOf} returns for a store holding a head and a revision
 * for each of `ids` on the default branch, in the space scope, and one more
 * on another branch; with no `head` table at all when `heads` is false. The
 * store is removed once read.
 */
async function aclSpacesOfStore(
  ids: string[],
  opts: { heads?: boolean } = {},
): Promise<string[]> {
  const path = await Deno.makeTempFile({ suffix: ".sqlite" });
  try {
    const db = new Database(path);
    db.exec(`
      CREATE TABLE revision (
        branch TEXT NOT NULL DEFAULT '', id TEXT NOT NULL,
        scope_key TEXT NOT NULL DEFAULT 'space', seq INTEGER NOT NULL,
        op_index INTEGER NOT NULL, op TEXT NOT NULL, data JSON,
        commit_seq INTEGER NOT NULL,
        PRIMARY KEY (branch, id, scope_key, seq, op_index)
      );`);
    if (opts.heads !== false) {
      db.exec(`
        CREATE TABLE head (
          branch TEXT NOT NULL, id TEXT NOT NULL,
          scope_key TEXT NOT NULL DEFAULT 'space', seq INTEGER NOT NULL,
          op_index INTEGER NOT NULL, op TEXT NOT NULL,
          PRIMARY KEY (branch, id, scope_key)
        );`);
    }
    const rows = [
      ...ids.map((id) => ["", id] as const),
      ["branch-b", "of:did:key:zOnAnotherBranch"] as const,
    ];
    rows.forEach(([branch, id], index) => {
      const seq = index + 1;
      db.prepare(
        `INSERT INTO revision (branch, id, seq, op_index, op, data, commit_seq)
         VALUES (?, ?, ?, 0, 'set', '{"value":{}}', ?)`,
      ).run(branch, id, seq, seq);
      if (opts.heads !== false) {
        db.prepare(
          `INSERT INTO head (branch, id, seq, op_index, op)
           VALUES (?, ?, ?, 0, 'set')`,
        ).run(branch, id, seq);
      }
    });
    db.close();
    const space = openSpace(path);
    try {
      return aclSpacesOf(space);
    } finally {
      space.close();
    }
  } finally {
    await Deno.remove(path);
  }
}

describe("topics-snapshot-lib", () => {
  describe("argumentIdOf", () => {
    //
    // Both encodings
    //
    // Both encodings reach a reader of a real snapshot, and a reader that knows
    // only one of them reports the other as "no argument entity" — for the
    // export, that aborts the run rather than skipping a field.
    //

    it("reads the id out of a sigil-encoded link", () => {
      const document = {
        argument: { "/": { "link@1": { id: "of:fid1:arg" } } },
      };
      expect(argumentIdOf(document)).toBe("of:fid1:arg");
    });

    it("reads the id out of a FabricLink the codec restored", () => {
      const document = { argument: new FabricLink({ id: "of:fid1:arg" }) };
      expect(argumentIdOf(document)).toBe("of:fid1:arg");
    });

    //
    // Neither encoding
    //
    // A document that links nothing, and one whose `argument` is not a link at
    // all, both read as no argument entity.
    //

    it("returns undefined when the document links nothing", () => {
      expect(argumentIdOf({})).toBeUndefined();
      expect(argumentIdOf({ argument: "not a link" })).toBeUndefined();
    });
  });

  describe("aclSpacesOf", () => {
    it("returns the DID of each access-control document on the default branch, and of no other document", async () => {
      expect(
        await aclSpacesOfStore([
          "of:did:key:zSpace",
          "of:fid1:topic",
          "of:ba4jcbtopic",
        ]),
      ).toEqual(["did:key:zSpace"]);
    });

    it("returns none for a store with no access-control document", async () => {
      expect(await aclSpacesOfStore(["of:fid1:topic"])).toEqual([]);
    });

    it("returns none for a store with no `head` table", async () => {
      expect(await aclSpacesOfStore(["of:did:key:zSpace"], { heads: false }))
        .toEqual([]);
    });
  });
});
