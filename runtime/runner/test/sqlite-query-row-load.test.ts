import { expect } from "@std/expect";

import { Identity } from "@commonfabric/identity";
import { waitForCellValue } from "@commonfabric/integration/wait-for-cell-value";
import type { URI } from "@commonfabric/memory/interface";
import { table } from "@commonfabric/memory/sqlite/schema";
import type { SqliteDbRef } from "@commonfabric/memory/v2";
import type * as MemoryV2Server from "@commonfabric/memory/v2/server";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import { createBuilder } from "../src/builder/factory.ts";
import type { JSONSchema } from "../src/builder/types.ts";
import { encodeCfLinkValue } from "../src/builtins/sqlite/cf-link.ts";
import { parseLink } from "../src/link-utils.ts";
import { Runtime } from "../src/runtime.ts";
import {
  EmulatedStorageManager,
  newLoopbackServer,
} from "../src/storage/v2-emulate.ts";
import { createTrustedBuilder } from "./support/trusted-builder.ts";

/** One load the reader's storage provider was asked for. */
type Load = { id: URI; schema: unknown };

/**
 * The row schema the transformer injects for
 * `db.query<{ id: number; topic: Cell<Topic> }>(...)`.
 */
const ROW_SCHEMA = {
  type: "object",
  properties: {
    id: { type: "number" },
    topic: { type: "object", asCell: ["cell"] },
  },
} as unknown as JSONSchema;

/**
 * The schema the reader holds the query's result under. It names `pending`
 * and nothing else, so no read through it reaches a row.
 */
const RESULT_SCHEMA = {
  type: "object",
  properties: { pending: { type: "boolean" } },
} as const satisfies JSONSchema;

const MEMBERS_SQL =
  "SELECT id, note, member_cf_link AS topic FROM members ORDER BY id";

/** The `members` table, with `note` labeled where `labeled` is set. */
const membersTables = (labeled: boolean) => ({
  members: table({
    id: "integer primary key",
    note: labeled
      ? {
        type: "string",
        sqlType: "text",
        ifc: { confidentiality: ["secret"] },
      }
      : "text",
    member_cf_link: "text",
  }),
});

describe("sqlite-query-row-load", () => {
  // Two runtimes share one memory server. The writer stores the topics, the
  // detail document each topic links to, and the table whose rows link to the
  // topics. The reader runs the query, so whatever its replica holds of the
  // topics afterwards, the settle loaded. The reader's provider records every
  // load it is asked for, with the schema the load selects through.

  let server: MemoryV2Server.Server;
  let writerStorage: EmulatedStorageManager;
  let readerStorage: EmulatedStorageManager;
  let writer: Runtime;
  let reader: Runtime;
  let space: `did:${string}:${string}`;
  let cf: ReturnType<typeof createBuilder>["commonfabric"];
  let loads: Load[];

  beforeEach(async () => {
    const signer = await Identity.fromPassphrase(
      `rowload-${crypto.randomUUID()}`,
    );
    space = signer.did();
    server = newLoopbackServer({ subscriptionRefreshDelayMs: 0 });
    writerStorage = EmulatedStorageManager.connectTo(server, { as: signer });
    readerStorage = EmulatedStorageManager.connectTo(server, { as: signer });
    writer = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: writerStorage,
    });
    reader = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: readerStorage,
    });
    ({ commonfabric: cf } = createTrustedBuilder(reader));

    loads = [];
    const provider = readerStorage.open(space);
    const sync = provider.sync.bind(provider);
    provider.sync = (id, selector, ...rest) => {
      loads.push({ id, schema: selector?.schema });
      return sync(id, selector, ...rest);
    };
  });

  afterEach(async () => {
    await reader?.dispose();
    await writer?.dispose();
    await readerStorage?.close();
    await writerStorage?.close();
    await server?.close();
  });

  /**
   * Stores two topics, each linking to a detail document of its own, and a
   * `members` table with one row per topic. Returns the database handle and
   * the ids of the topic and detail documents.
   */
  const seedTopics = async (
    labeled: boolean,
  ): Promise<{ db: SqliteDbRef; linked: URI[] }> => {
    const tx = writer.edit();
    const linked: URI[] = [];
    const encoded: string[] = [];
    for (const name of ["first", "second"]) {
      const detail = writer.getCell<{ body: string }>(
        space,
        `detail-${name}`,
        undefined,
        tx,
      );
      detail.set({ body: `the body of ${name}` });
      const topic = writer.getCell<{ title: string; detail: unknown }>(
        space,
        `topic-${name}`,
        undefined,
        tx,
      );
      topic.set({ title: name, detail });
      linked.push(
        topic.getAsNormalizedFullLink().id,
        detail.getAsNormalizedFullLink().id,
      );
      encoded.push(encodeCfLinkValue(topic));
    }
    const db: SqliteDbRef = {
      id: `of:rowload-${crypto.randomUUID()}`,
      tables: membersTables(labeled),
    };
    tx.recordSqliteWrite!(space, {
      op: "sqlite",
      db,
      sql: "INSERT INTO members (id, note, member_cf_link) VALUES " +
        "(1, 'a', ?), (2, 'b', ?)",
      params: encoded,
    });
    const res = await tx.commit().settled;
    if (res.error) throw res.error;
    return { db, linked };
  };

  /** Runs the typed query over `db` on the reader, and waits for its rows. */
  const settleQuery = async (db: SqliteDbRef) => {
    const tx = reader.edit();
    const queryPattern = cf.pattern(
      () =>
        cf.sqliteQuery({
          db,
          sql: MEMBERS_SQL,
          reactOn: db,
          rowSchema: ROW_SCHEMA,
          // The raw handle object stands in for a `sqliteDatabase` result
          // here.
          // deno-lint-ignore no-explicit-any
        } as any),
      { type: "object", properties: {} },
      RESULT_SCHEMA,
    );
    const result = reader.run(
      tx,
      queryPattern,
      {},
      reader.getCell(space, "rowload-result", RESULT_SCHEMA, tx),
    );
    await tx.commit().settled;
    // The wait reads `pending` alone. A read of the rows would follow their
    // links, and the documents it loaded could not be told from the settle's.
    await waitForCellValue<boolean>(
      reader,
      result.key("pending"),
      (pending) => pending === false,
    );
    expect(result.key("error").getRaw()).toBeUndefined();
    await reader.settled();
    await readerStorage.synced();
    return result;
  };

  /** The row document each stored result slot links to, in row order. */
  const rowDocIds = (result: ReturnType<Runtime["getCell"]>): string[] => {
    const raw = result.key("result").getRaw() as unknown[];
    return raw.map((entry) => {
      const link = parseLink(entry as Parameters<typeof parseLink>[0], result);
      if (!link?.id) throw new Error("a result row is stored inline");
      return link.id;
    });
  };

  for (const labeled of [false, true]) {
    describe(`a query over ${labeled ? "a labeled" : "an unlabeled"} table`, () => {
      it("loads each row document with no schema", async () => {
        const { db } = await seedTopics(labeled);
        const result = await settleQuery(db);

        const rows = rowDocIds(result);
        expect(rows.length).toBe(2);
        const rowLoads = loads.filter((load) => rows.includes(load.id));
        expect(rowLoads.map((load) => load.id).sort()).toEqual(
          [...rows].sort(),
        );
        expect(rowLoads.map((load) => load.schema)).toEqual([false, false]);
      });

      it("loads none of the documents its rows link to", async () => {
        const { db, linked } = await seedTopics(labeled);
        await settleQuery(db);

        const { replica } = readerStorage.open(space);
        const held = linked.filter((id) =>
          replica.getDocument(id) !== undefined
        );
        expect(held).toEqual([]);
        expect(loads.filter((load) => linked.includes(load.id))).toEqual([]);
      });
    });
  }
});
