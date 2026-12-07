import { expect } from "@std/expect";
import { toFileUrl } from "@std/path";

import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import { encodeMemoryBoundary } from "../v2.ts";
import { readAclHeads } from "../v2/acl-heads.ts";
import { applyCommit, close, type Engine, open } from "../v2/engine.ts";

const SPACE = "did:key:z6MkAclHeadsSpace";
const ALICE = "did:key:z6MkAclHeadsAlice";
const BOB = "did:key:z6MkAclHeadsBob";
const CAROL = "did:key:z6MkAclHeadsCarol";
const ACL = `of:${SPACE}`;

describe("acl-heads", () => {
  describe("readAclHeads()", () => {
    let path: string;
    let engine: Engine;
    let localSeq: number;

    beforeEach(async () => {
      path = await Deno.makeTempFile({ suffix: ".sqlite" });
      engine = await open({ url: toFileUrl(path) });
      localSeq = 1;
    });

    afterEach(async () => {
      close(engine);
      await Deno.remove(path);
    });

    /** Sets each of `values` at its id, in one authored commit of alice's. */
    const setAll = (values: Record<string, unknown>) =>
      applyCommit(engine, {
        sessionId: "session:alice",
        space: SPACE,
        principal: ALICE,
        commit: {
          localSeq: localSeq++,
          reads: { confirmed: [], pending: [] },
          operations: Object.entries(values).map(([id, value]) => ({
            op: "set",
            id,
            value: { value },
          })),
        },
      } as never);

    it("returns the ACL document's head, and none of a document whose id is the ACL document's in other letter case", () => {
      setAll({
        [ACL]: { [ALICE]: "OWNER" },
        [ACL.toUpperCase()]: { deleted: { by: ALICE } },
        "of:doc": { n: 1 },
      });

      expect(readAclHeads(engine.database).map((head) => head.id)).toEqual([
        ACL,
      ]);
    });

    it("returns as text a payload the store holds as a value object", () => {
      const acl = { [ALICE]: "OWNER", [BOB]: "WRITE", [CAROL]: "READ" };
      setAll({ [ACL]: acl });
      expect(
        engine.database.prepare(
          `SELECT typeof(data) AS stored FROM revision WHERE id = ?`,
        ).all<{ stored: string }>(ACL),
      ).toEqual([{ stored: "integer" }]);

      expect(readAclHeads(engine.database).map((head) => head.data)).toEqual([
        encodeMemoryBoundary({ value: acl }),
      ]);
    });

    it("bounds each table's search in its plan by the document id", () => {
      // A plan line names the columns its search is bounded by. A search
      // bounded by the branch alone visits every head the store holds.

      setAll({ [ACL]: { [ALICE]: "OWNER" } });
      const prepared: string[] = [];
      const prepare = engine.database.prepare.bind(engine.database);
      engine.database.prepare = (sql) => {
        prepared.push(sql);
        return prepare(sql);
      };

      readAclHeads(engine.database);

      expect(prepared).toHaveLength(1);
      const plan = prepare(`EXPLAIN QUERY PLAN ${prepared[0]}`).all<
        { detail: string }
      >();
      expect(plan.length).toBeGreaterThan(0);
      expect(
        plan.map(({ detail }) => detail).filter((detail) =>
          !/^SEARCH .*\bid[=>]\?/.test(detail)
        ),
      ).toEqual([]);
    });
  });
});
