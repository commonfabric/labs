import { expect } from "@std/expect";

import { Identity } from "@commonfabric/identity";
import { waitForCellValue } from "@commonfabric/integration/wait-for-cell-value";
import type { MemorySpace } from "@commonfabric/memory/interface";
import { table } from "@commonfabric/memory/sqlite/schema";
import type { SqliteDbRef } from "@commonfabric/memory/v2";
import * as Engine from "@commonfabric/memory/v2/engine";
import { useRealClock } from "@commonfabric/test-support/fake-clock";
import { withStuckNet } from "@commonfabric/test-support/stuck-net";
import { describe, it } from "@commonfabric/test-support/test";

import { encodeCfLinkValue } from "../src/builtins/sqlite/cf-link.ts";
import type { Cell } from "../src/cell.ts";
import { startServingMemoryServer } from "../src/executor/serving-memory-server.deno.ts";
import { parseLink } from "../src/link-utils.ts";
import { Runtime } from "../src/runtime.ts";
import type { IExtendedStorageTransaction } from "../src/storage/interface.ts";
import { EmulatedStorageManager } from "../src/storage/v2-emulate.ts";

// This file runs on the real clock because it drives a live ExecutorHost whose
// consequence-flush deadline and idle park are real-time policies; auto-advance
// would fire those timers as fast as they arm, which changes what the test
// observes rather than speeding it up.
useRealClock();

const owner = await Identity.fromPassphrase("executor sqlite row writes");
const space = owner.did() as MemorySpace;

/** How many rows the query's first run returns. */
const ROWS = 200;

/** A table the query reads, the piece reading it, and how a row is made. */
type Shape = {
  /** How the case names the shape. */
  name: string;

  /** The source of the piece, whose query runs again when `tick` moves. */
  source: string;

  /** The handle's table declaration. */
  tables: SqliteDbRef["tables"];

  /** The columns of `notes` that `row()` gives values for, in its order. */
  columns: string;

  /** Writes what row `n` needs into `tx`, and returns its `VALUES` tuple. */
  row(tx: IExtendedStorageTransaction, runtime: Runtime, n: number): string;

  /**
   * Whether a column is labeled. A labeled handle has the server load the
   * column-metadata library, which stays loaded for the life of the process,
   * so such a case is exempt from the dynamic-library leak check.
   */
  labeled?: true;
};

/** The piece over `notes (id, body)`, shared by two shapes below. */
const NOTES_SOURCE = `
import { pattern, sqliteQuery, type SqliteDb } from "commonfabric";
export default pattern<{ db: SqliteDb; tick: number }, { query: any }>(
  ({ db, tick }) => ({
    query: sqliteQuery({
      db,
      sql: "SELECT id, body FROM notes ORDER BY id",
      reactOn: tick,
    }),
  }),
);
`;

const shapes: Shape[] = [
  {
    name: "rows of plain columns",
    source: NOTES_SOURCE,
    tables: { notes: table({ id: "integer primary key", body: "text" }) },
    columns: "id, body",
    row: (_tx, _runtime, n) => `(${n}, 'note ${n}')`,
  },
  {
    // A labeled row is keyed on its label as well as its content, and its
    // document carries the label from its first write.
    name: "rows of a labeled column",
    source: NOTES_SOURCE,
    tables: {
      notes: table({
        id: "integer primary key",
        body: {
          type: "string",
          sqlType: "text",
          ifc: { confidentiality: ["secret"] },
        },
      }),
    },
    columns: "id, body",
    row: (_tx, _runtime, n) => `(${n}, 'note ${n}')`,
    labeled: true,
  },
  {
    // Each row links to a topic document of its own through a typed
    // `_cf_link` column, as a listing over an indexed collection returns its
    // members.
    name: "rows holding a link column",
    source: `
import { type Cell, pattern, sqliteQuery, type SqliteDb } from "commonfabric";
type Member = { id: number; topic: Cell<{ title: string }> };
export default pattern<{ db: SqliteDb; tick: number }, { query: any }>(
  ({ db, tick }) => ({
    query: sqliteQuery<Member>({
      db,
      sql: "SELECT id, member_cf_link AS topic FROM notes ORDER BY id",
      reactOn: tick,
    }),
  }),
);
`,
    tables: {
      notes: table({ id: "integer primary key", member_cf_link: "text" }),
    },
    columns: "id, member_cf_link",
    row: (tx, runtime, n) => {
      const topic = runtime.getCell<{ title: string }>(
        space,
        `row-writes-topic-${n}`,
        undefined,
        tx,
      );
      topic.set({ title: `topic ${n}` });
      return `(${n}, '${encodeCfLinkValue(topic).replaceAll("'", "''")}')`;
    },
  },
];

type QueryState = { pending?: boolean; result?: unknown[]; error?: unknown };

/** Inserts the rows numbered `first` to `last` into `db`, in `tx`. */
const insertRows = (
  tx: IExtendedStorageTransaction,
  runtime: Runtime,
  shape: Shape,
  db: SqliteDbRef,
  first: number,
  last: number,
): void => {
  const values: string[] = [];
  for (let n = first; n <= last; n++) values.push(shape.row(tx, runtime, n));
  tx.recordSqliteWrite!(space, {
    op: "sqlite",
    db,
    sql: `INSERT INTO notes (${shape.columns}) VALUES ${values.join(", ")}`,
  });
};

describe("executor-sqlite-row-writes", () => {
  // A client starts the piece on a serving loop, so the serving runtime runs
  // the query and its completion writes the rows. The client then adds one
  // row and moves `tick` in one commit, and the case reads the space's store
  // for every revision of a row document the second run wrote.

  for (const shape of shapes) {
    for (const storeReadThrough of [false, true]) {
      const posture = storeReadThrough ? "with" : "without";
      it({
        name:
          `writes the document of the one row a served re-run adds, and none of the rows it kept, for ${shape.name} ${posture} the store read-through`,
        ...(shape.labeled ? { sanitizeResources: false } : {}),
      }, async () => {
        await using serving = await startServingMemoryServer({
          apiUrl: new URL(import.meta.url),
          worker: false,
          policy: { storeReadThrough },
        });
        const runtime = new Runtime({
          apiUrl: new URL(import.meta.url),
          storageManager: EmulatedStorageManager.connectTo(serving.server, {
            as: owner,
          }),
          experimental: { serverExecution: true },
        });
        let cancel: (() => void) | undefined;
        try {
          const db: SqliteDbRef = {
            id: `of:row-writes-${crypto.randomUUID()}`,
            tables: shape.tables,
          };
          const seed = runtime.edit();
          insertRows(seed, runtime, shape, db, 1, ROWS);
          expect((await seed.commit().settled).error).toBeUndefined();

          const pattern = await runtime.patternManager.compilePattern({
            main: "/main.tsx",
            files: [{ name: "/main.tsx", contents: shape.source }],
          }, { space });
          const argument = runtime.getCell<{ db: SqliteDbRef; tick: number }>(
            space,
            "row-writes-input",
            pattern.argumentSchema,
          );
          const result = runtime.getCell<{ query: QueryState }>(
            space,
            "row-writes-result",
            pattern.resultSchema,
          );
          const start = runtime.edit();
          argument.withTx(start).set({ db, tick: 0 });
          runtime.run(start, pattern, argument, result);
          expect((await start.commit().settled).error).toBeUndefined();
          cancel = result.sink(() => {});

          const settledWith = (rows: number) =>
            waitForCellValue<QueryState>(
              runtime,
              result.key("query"),
              (query) =>
                query?.pending === false && query.result?.length === rows,
              { stuckLabel: `the query's result of ${rows} rows` },
            );
          expect((await settledWith(ROWS)).error).toBeUndefined();
          const host = serving.host.host!;
          await withStuckNet(
            host.whenQuiescent(),
            "the first run's quiescence",
          );
          const query = result.key("query").resolveAsCell() as Cell<
            QueryState
          >;
          const rowDocuments = (): string[] =>
            (query.key("result").getRaw() as unknown[]).map((slot) =>
              parseLink(slot as Parameters<typeof parseLink>[0], query)!.id!
            );
          const kept = rowDocuments();
          const engine = await serving.server.engineForSpace(space);
          const firstRunThrough = Engine.serverSeq(engine);

          const grow = runtime.edit();
          insertRows(grow, runtime, shape, db, ROWS + 1, ROWS + 1);
          argument.withTx(grow).key("tick").set(1);
          expect((await grow.commit().settled).error).toBeUndefined();
          const second = await settledWith(ROWS + 1);
          await withStuckNet(
            host.whenQuiescent(),
            "the second run's quiescence",
          );

          expect(second.error).toBeUndefined();
          const afterRows = rowDocuments();
          expect(afterRows.slice(0, ROWS)).toEqual(kept);
          const added = afterRows[ROWS];
          expect(kept).not.toContain(added);
          const rows = new Set(afterRows);
          const rowRevisions = engine.database.prepare(
            `SELECT id FROM revision WHERE branch = '' AND seq > ?`,
          ).all<{ id: string }>(firstRunThrough).filter(({ id }) =>
            rows.has(id)
          );
          expect(rowRevisions.map(({ id }) => id)).toEqual([added]);
        } finally {
          cancel?.();
          await serving.host.close();
          await runtime.dispose();
        }
      });
    }
  }
});
