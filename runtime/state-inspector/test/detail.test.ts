/**
 * The detail pass over a LEGACY process cell — a `{ $TYPE, resultRef, … }`
 * value from before the modern piece manifest.
 *
 * This is the one place `detail.ts` derives an entity's owned-cell manifest by
 * WALKING a value for links rather than reading a manifest the store wrote, so
 * it is where the link walk decides what the detail says a piece owns. Nothing
 * else covered it, which is why a longer comment inside the block moved the
 * coverage gate: the whole block was unexecuted.
 *
 * LEGACY-PROCESS-CELL: retires with the process-cell era, together with the
 * `regime === "legacy"` branches in `model.ts` and `detail.ts`.
 */

import { expect } from "@std/expect";
import { Database } from "@db/sqlite";
import {
  labelTreeOf,
  type StoredCfcLabelTree,
} from "@commonfabric/memory/v2/cfc-label-tree";
import { storedCfcLabelHash } from "@commonfabric/memory/v2/cfc-stored-envelope";

import { openSpace, type SpaceDb } from "../db.ts";
import { buildAllDetails, type EntityDetail } from "../detail.ts";
import { reconstructDocument } from "../reconstruct.ts";
import { entityTimeline } from "../timetravel.ts";
import {
  afterAll,
  beforeAll,
  describe,
  it,
} from "@commonfabric/test-support/test";

const SCHEMA = `
CREATE TABLE "commit" (
  seq INTEGER NOT NULL PRIMARY KEY, branch TEXT NOT NULL DEFAULT '',
  session_id TEXT NOT NULL, local_seq INTEGER NOT NULL,
  invocation_ref TEXT, authorization_ref TEXT,
  original JSON NOT NULL, resolution JSON NOT NULL,
  created_at TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE TABLE revision (
  branch TEXT NOT NULL DEFAULT '', id TEXT NOT NULL,
  scope_key TEXT NOT NULL DEFAULT 'space', seq INTEGER NOT NULL,
  op_index INTEGER NOT NULL, op TEXT NOT NULL, data JSON, commit_seq INTEGER NOT NULL,
  PRIMARY KEY (branch, id, scope_key, seq, op_index)
);
`;

/** A plain-JSON sigil link to an entity id. */
const link = (id: string) => ({ "/": { "link@1": { id, path: [] } } });

function seed(path: string) {
  const db = new Database(path, { create: true });
  db.exec(SCHEMA);
  const commit = db.prepare(
    `INSERT INTO "commit" (seq, session_id, local_seq, original, resolution)
     VALUES (?, ?, ?, '{}', '{}')`,
  );
  const rev = db.prepare(
    `INSERT INTO revision (id, seq, op_index, op, data, commit_seq)
     VALUES (?, ?, 0, 'set', ?, ?)`,
  );
  const session = "session:did:key:zSpaceAAAA:11111111-2222-3333";

  // The legacy process cell. `internal` is a plain value holding links at
  // assorted depths rather than a manifest, so the detail has to walk it.
  commit.run(1, session, 1);
  rev.run(
    "of:process",
    1,
    JSON.stringify({
      value: {
        $TYPE: "recipe",
        resultRef: link("of:result"),
        argument: link("of:arg"),
        internal: {
          counter: link("of:owned-1"),
          nested: { deeper: [link("of:owned-2")] },
        },
      },
    }),
    1,
  );

  // Its result cell, which is where a legacy process cell's name lives. A
  // legacy result links back to its process cell through a TOP-LEVEL `source`,
  // which is what classifies it as a piece rather than a free cell.
  commit.run(2, session, 2);
  rev.run(
    "of:result",
    2,
    JSON.stringify({
      value: { $NAME: "Legacy Notebook", $UI: {} },
      source: link("of:process"),
    }),
    2,
  );

  // The three cells the process cell names: its argument and its two owned.
  ["of:arg", "of:owned-1", "of:owned-2"].forEach((id, index) => {
    const seq = index + 3;
    commit.run(seq, session, seq);
    rev.run(id, seq, JSON.stringify({ value: { n: seq } }), seq);
  });
  db.close();
}

describe("detail", () => {
  describe("a legacy process cell", () => {
    let dir: string;
    let space: SpaceDb;
    let detail: EntityDetail;

    beforeAll(async () => {
      dir = await Deno.makeTempDir({
        prefix: "state-inspector-legacy-detail-",
      });
      const path = `${dir}/did:key:zSpaceAAAA.sqlite`;
      seed(path);
      space = openSpace(path);
      detail = buildAllDetails(space).details.find((d) =>
        d.id === "of:process"
      )!;
    });

    afterAll(async () => {
      space.close();
      await Deno.remove(dir, { recursive: true });
    });

    it("classifies the entity as a legacy process piece", () => {
      expect(detail.kind).toBe("piece");
      expect(detail.regime).toBe("legacy");
      expect(detail.role).toBe("piece (legacy process)");
    });

    it("resolves `resultRef` to the result cell as the detail's result lineage", () => {
      expect(detail.lineage.result?.id).toBe("of:result");
    });

    it("names the owned cells by walking `internal`, at every depth it holds them", () => {
      // The manifest a modern piece stores explicitly, recovered here by the
      // link walk — which is the whole reason this path reads a value for links.
      expect(detail.lineage.internal?.map((r) => r.id).sort()).toEqual([
        "of:owned-1",
        "of:owned-2",
      ]);
    });

    it("resolves each walked link to its target's label, not just its id", () => {
      const result = detail.lineage.result!;
      expect(result.kind).toBe("piece");
      expect(result.label).toBe("Legacy Notebook");
    });

    it("reports the process cell's own outgoing links with the path each sat at", () => {
      const at = new Map(detail.outLinks.map((l) => [l.id, l.at]));
      expect(at.get("of:result")).toBe("resultRef");
      expect(at.get("of:owned-2")).toBe("internal/nested/deeper/0");
    });
  });

  describe("an entity carrying labels and an unrecognized shape", () => {
    let dir: string;
    let space: SpaceDb;
    let details: Map<string, EntityDetail>;
    let treeAsSet: StoredCfcLabelTree<Record<string, unknown>>;
    let SEALED: string;

    beforeAll(async () => {
      dir = await Deno.makeTempDir({ prefix: "state-inspector-detail-" });
      const path = `${dir}/did:key:zSpaceBBBB.sqlite`;
      const db = new Database(path, { create: true });
      db.exec(SCHEMA);
      db.exec(
        `INSERT INTO "commit" (seq, session_id, local_seq, original, resolution)
           VALUES (1, 'session:did:key:zSpaceBBBB:s', 1, '{}', '{}'),
                  (2, 'session:did:key:zSpaceBBBB:s', 2, '{}', '{}')`,
      );
      const rev = db.prepare(
        `INSERT INTO revision (id, seq, op_index, op, data, commit_seq)
         VALUES (?, 1, 0, 'set', ?, 1)`,
      );
      rev.run(
        "of:labeled",
        JSON.stringify({
          value: { a: 1 },
          cfc: {
            labelMap: {
              entries: [{
                path: ["a"],
                label: {
                  confidentiality: [
                    "plain",
                    { type: "https://example.com/atom/Caller", name: "alice" },
                    { type: "Room" },
                    { subject: "bob" },
                    7,
                  ],
                  integrity: [{ type: "a/b/Signed", symbol: "sig" }],
                },
              }],
            },
          },
        }),
      );
      const plain: Record<string, unknown> = { confidentiality: ["plain"] };
      const signed: Record<string, unknown> = {
        integrity: [{ type: "a/b/Signed", symbol: "sig" }],
      };
      rev.run(
        "of:tree",
        JSON.stringify({
          value: { a: 1, b: 2 },
          cfc: {
            version: 3,
            schemaHash: "fid1:schema",
            labelMap: labelTreeOf(
              [
                { path: ["a", "deep"], origin: "declared", label: plain },
                {
                  path: ["b"],
                  origin: "derived",
                  observes: "value",
                  label: signed,
                },
                { path: ["b"], origin: "declared", label: plain },
              ],
              (label) => storedCfcLabelHash(label)!,
            ),
          },
        }),
      );
      // A tree a later commit changed in place: its second revision holds
      // operations on members of the tree, as a persist that writes only
      // the rows that differ leaves them.
      const nameOf = (label: Record<string, unknown>) =>
        storedCfcLabelHash(label)!;
      const sealed: Record<string, unknown> = { confidentiality: ["sealed"] };
      treeAsSet = labelTreeOf(
        [
          { path: ["a", "deep"], origin: "declared", label: plain },
          { path: ["b"], origin: "derived", observes: "value", label: signed },
          { path: ["b"], origin: "declared", label: plain },
        ],
        nameOf,
      );
      SEALED = nameOf(sealed).slice(0, 8);
      rev.run(
        "of:tree-changed",
        JSON.stringify({
          value: { a: 1, b: 2 },
          cfc: { version: 3, schemaHash: "fid1:schema", labelMap: treeAsSet },
        }),
      );
      db.prepare(
        `INSERT INTO revision (id, seq, op_index, op, data, commit_seq)
         VALUES ('of:tree-changed', 2, 0, 'patch', ?, 2)`,
      ).run(JSON.stringify([
        { op: "add", path: "/value/c", value: 3 },
        { op: "add", path: `/cfc/labelMap/labels/${SEALED}`, value: sealed },
        { op: "remove", path: "/cfc/labelMap/rows/.a" },
        { op: "replace", path: "/cfc/labelMap/rows/.b/k25", value: SEALED },
        { op: "add", path: "/cfc/labelMap/rows/.c/k8", value: SEALED },
      ]));
      rev.run("of:odd", JSON.stringify({ unexpected: 1 }));
      db.close();
      space = openSpace(path);
      details = new Map(
        buildAllDetails(space).details.map((detail) => [detail.id, detail]),
      );
    });

    afterAll(async () => {
      space.close();
      await Deno.remove(dir, { recursive: true });
    });

    it("renders each label atom as its type's last segment and its qualifier", () => {
      const [entry] = details.get("of:labeled")!.cfc!.entries;
      expect(entry.path).toBe("a");
      expect(entry.confidentiality).toEqual([
        "plain",
        "Caller:alice",
        "Room",
        "atom:bob",
        "7",
      ]);
      expect(entry.integrity).toEqual(["Signed:sig"]);
    });

    it("renders the rows of a version-3 label tree as the entries they stand for, by path, then origin", () => {
      const cfc = details.get("of:tree")!.cfc!;
      expect(cfc.schemaHash).toBe("fid1:schema");
      expect(cfc.entries.map((entry) => [
        entry.path,
        entry.confidentiality,
        entry.integrity,
      ])).toEqual([
        ["a/deep", ["plain"], []],
        ["b", ["plain"], []],
        ["b", [], ["Signed:sig"]],
      ]);
    });

    it("renders the entries of a version-3 label tree that a later revision changed by its members", () => {
      const cfc = details.get("of:tree-changed")!.cfc!;
      expect(cfc.entries.map((entry) => [
        entry.path,
        entry.confidentiality,
        entry.integrity,
      ])).toEqual([
        ["b", ["plain"], []],
        ["b", ["sealed"], []],
        ["c", ["sealed"], []],
      ]);
    });

    it("reconstructs the label tree of each revision of a document whose tree a revision changed by its members", () => {
      const labelMapAt = (atSeq: number) =>
        (reconstructDocument(space, { id: "of:tree-changed", atSeq }) as {
          cfc: { labelMap: StoredCfcLabelTree };
        }).cfc.labelMap;
      const [PLAIN, SIGNED] = Object.keys(treeAsSet.labels);

      expect(labelMapAt(1)).toEqual(treeAsSet);
      expect(labelMapAt(2)).toEqual({
        version: 2,
        labels: {
          ...treeAsSet.labels,
          [SEALED]: { confidentiality: ["sealed"] },
        },
        rows: {
          ".b": { k8: PLAIN, k25: SEALED },
          ".c": { k8: SEALED },
        },
      });
      expect(Object.keys(labelMapAt(2).labels)).toContain(SIGNED);
    });

    it("reports a known state after a revision that changed a label tree by its members", () => {
      const steps = entityTimeline(space, { id: "of:tree-changed" });

      expect(steps.map((step) => [step.op, step.exists, step.changes]))
        .toEqual([["set", true, 1], ["patch", true, 1]]);
      expect(steps.some((step) => step.stateKnown === false)).toBe(false);
    });

    it("gives an entity of no recognized kind the generic role", () => {
      const odd = details.get("of:odd")!;
      expect(odd.kind).toBe("unknown");
      expect(odd.role).toBe("entity");
      expect(details.get("of:labeled")!.role).toBe("free cell");
    });
  });
});
