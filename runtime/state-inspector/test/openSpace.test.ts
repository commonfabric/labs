import { expect } from "@std/expect";
import { Database } from "@db/sqlite";
import { toFileUrl } from "@std/path";

import {
  type ClientCommit,
  encodeMemoryBoundary,
} from "@commonfabric/memory/v2";
import { applyCommit, close, open } from "@commonfabric/memory/v2/engine";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import { openSpace, type SpaceDb, type StoredCommitCells } from "../db.ts";

/** A document long enough for the engine to store it by value id. */
const DOCUMENT = {
  value: { title: "a synthetic title long enough to be stored by value id" },
};

/** The second commit of the store `writeEngineStore()` writes. */
const SECOND_COMMIT: ClientCommit = {
  localSeq: 2,
  reads: { confirmed: [], pending: [] },
  operations: [{ op: "set", id: "of:doc", value: DOCUMENT }],
};

/** Writes a store of two commits through the engine and returns its path. */
async function writeEngineStore(dir: string): Promise<string> {
  const path = `${dir}/engine.sqlite`;
  const engine = await open({ url: toFileUrl(path) });
  try {
    applyCommit(engine, {
      sessionId: "session:readers",
      commit: {
        localSeq: 1,
        reads: { confirmed: [], pending: [] },
        operations: [{ op: "set", id: "of:first", value: { value: 1 } }],
      },
    });
    applyCommit(engine, {
      sessionId: "session:readers",
      commit: SECOND_COMMIT,
    });
  } finally {
    close(engine);
  }
  return path;
}

/**
 * Writes a store as one from before the compact form holds it, with every
 * payload as text, no `digest` or `reads` column and no stored values, and
 * returns its path.
 */
function writeTextStore(dir: string): string {
  const path = `${dir}/text.sqlite`;
  const db = new Database(path);
  try {
    db.exec(`
CREATE TABLE "commit" (
  seq         INTEGER NOT NULL PRIMARY KEY,
  branch      TEXT    NOT NULL DEFAULT '',
  session_id  TEXT    NOT NULL,
  local_seq   INTEGER NOT NULL,
  original    JSON    NOT NULL,
  resolution  JSON    NOT NULL
);
CREATE TABLE revision (
  branch      TEXT    NOT NULL DEFAULT '',
  id          TEXT    NOT NULL,
  scope_key   TEXT    NOT NULL DEFAULT 'space',
  seq         INTEGER NOT NULL,
  op_index    INTEGER NOT NULL,
  op          TEXT    NOT NULL,
  data        JSON,
  commit_seq  INTEGER NOT NULL,
  PRIMARY KEY (branch, id, scope_key, seq, op_index)
);
INSERT INTO "commit" (seq, session_id, local_seq, original, resolution)
VALUES (1, 'session:text', 1, '{"operations":[]}', '{"seq":1}');
INSERT INTO revision (id, seq, op_index, op, data, commit_seq)
VALUES ('of:text', 1, 0, 'set', '{"value":1}', 1);
`);
  } finally {
    db.close();
  }
  return path;
}

/** The names of the SQL functions the connection `db` can call. */
function functionNames(db: Database): string[] {
  const statement = db.prepare(
    `SELECT DISTINCT name FROM pragma_function_list ORDER BY name`,
  );
  try {
    return statement.all<{ name: string }>().map(({ name }) => name);
  } finally {
    statement.finalize();
  }
}

describe("openSpace()", () => {
  let dir: string;
  let space: SpaceDb | undefined;

  beforeEach(async () => {
    dir = await Deno.makeTempDir({ prefix: "open-space-" });
  });

  afterEach(async () => {
    space?.close();
    space = undefined;
    await Deno.remove(dir, { recursive: true });
  });

  it("registers no SQL function and creates no temporary object on a store the engine wrote", async () => {
    const path = await writeEngineStore(dir);
    const plain = new Database(path, { readonly: true });
    let builtIn: string[];
    try {
      builtIn = functionNames(plain);
    } finally {
      plain.close();
    }

    space = openSpace(path);

    expect(functionNames(space.db)).toEqual(builtIn);
    expect(space.all(`SELECT name FROM sqlite_temp_master`)).toEqual([]);
  });

  describe("valueText()", () => {
    it("returns the text of a document the engine stored by value id", async () => {
      space = openSpace(await writeEngineStore(dir));
      const row = space.get<{ data: string | number | null; kind: string }>(
        `SELECT data, typeof(data) AS kind FROM revision WHERE id = 'of:doc'`,
      );

      expect(row?.kind).toBe("integer");
      expect(space.valueText(row?.data ?? null)).toBe(
        encodeMemoryBoundary(DOCUMENT),
      );
    });

    it("returns a text cell as it is", () => {
      space = openSpace(writeTextStore(dir));

      expect(space.valueText('{"value":1}')).toBe('{"value":1}');
    });

    it("returns `null` for a `null` cell", async () => {
      space = openSpace(await writeEngineStore(dir));

      expect(space.valueText(null)).toBeNull();
    });

    it("returns text that says why for a value id the store holds no value under", async () => {
      space = openSpace(await writeEngineStore(dir));

      expect(space.valueText(987_654_321)).toMatch(/^unreadable: .*987654321/);
    });

    it("returns text that says why for a value id in a store with no stored values", () => {
      space = openSpace(writeTextStore(dir));

      expect(space.valueText(7)).toMatch(/^unreadable: .*value id 7/);
    });
  });

  describe("originalText()", () => {
    it("returns the submitted text of a commit the engine stored in the compact form", async () => {
      space = openSpace(await writeEngineStore(dir));
      const cells = space.get<StoredCommitCells>(
        `SELECT ${space.commitCells()} FROM "commit" WHERE seq = 2`,
      );

      expect(cells?.original).toBeInstanceOf(Uint8Array);
      expect(cells === undefined ? undefined : space.originalText(cells)).toBe(
        encodeMemoryBoundary(SECOND_COMMIT),
      );
    });

    it("returns the text of a commit the store holds as text", () => {
      space = openSpace(writeTextStore(dir));
      const cells = space.get<StoredCommitCells>(
        `SELECT ${space.commitCells()} FROM "commit" WHERE seq = 1`,
      );

      expect(cells === undefined ? undefined : space.originalText(cells)).toBe(
        '{"operations":[]}',
      );
    });

    it("returns text that says why for a compact row in a store with no stored values", () => {
      space = openSpace(writeTextStore(dir));

      expect(
        space.originalText({
          seq: 5,
          session_id: "session:text",
          original: Uint8Array.of(0x01, 0x7b, 0x7d),
          digest: null,
          reads: null,
        }),
      ).toMatch(/^unreadable: Commit 5 /);
    });
  });

  describe("resolutionText()", () => {
    it("returns the resolution of a commit the engine stored in the compact form", async () => {
      space = openSpace(await writeEngineStore(dir));
      const row = space.get<{ resolution: string | Uint8Array }>(
        `SELECT resolution FROM "commit" WHERE seq = 2`,
      );

      expect(row?.resolution).toBeInstanceOf(Uint8Array);
      expect(
        row === undefined ? undefined : space.resolutionText(2, row.resolution),
      ).toBe(encodeMemoryBoundary({ seq: 2 }));
    });

    it("returns a text cell as it is", () => {
      space = openSpace(writeTextStore(dir));

      expect(space.resolutionText(1, '{"seq":1}')).toBe('{"seq":1}');
    });
  });

  describe("commitCells()", () => {
    it("selects `NULL` as `digest` and `reads` from a `commit` table without those columns", () => {
      space = openSpace(writeTextStore(dir));

      expect(
        space.get(`SELECT ${space.commitCells()} FROM "commit" WHERE seq = 1`),
      ).toEqual({
        seq: 1,
        session_id: "session:text",
        original: '{"operations":[]}',
        digest: null,
        reads: null,
      });
    });

    it("selects each cell from the alias it is given", async () => {
      space = openSpace(await writeEngineStore(dir));

      expect(
        space.get(
          `SELECT ${space.commitCells("c")} FROM "commit" c
           JOIN revision r ON r.commit_seq = c.seq WHERE r.id = 'of:doc'`,
        ),
      ).toEqual(
        space.get(`SELECT ${space.commitCells()} FROM "commit" WHERE seq = 2`),
      );
    });
  });
});
