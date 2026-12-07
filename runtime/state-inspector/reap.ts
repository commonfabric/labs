// Verification of a reaped space store against the store it was reaped from
// (docs/specs/random-space-identities.md, "Reaping a deleted space"): the
// deletion commit and the deletion tombstone read back unchanged, the server
// sequence is the same, and nothing else of the space is left. Read-only on
// both files, and a second implementation of what the run keeps: the
// deletion is found here from the backup's own rows, and every table the
// result holds is held to it, so that a run that kept or dropped the wrong
// rows is caught by the store it left behind. Nothing here throws for what it
// finds in the files: each finding is a named check that fails.

import { describeFailure } from "@commonfabric/js-values/describe-failure";
import { isDeletionTombstone } from "@commonfabric/memory/acl";
import { aclIdCondition } from "@commonfabric/memory/v2/acl-heads";

import type { CompactionCheck, StoreVerification } from "./compaction.ts";
import { openSpace, type SpaceDb, type ValueCell } from "./db.ts";
import { decodeStored } from "./decode.ts";

/** The outcome of {@link verifyReap}. */
export type ReapVerification = StoreVerification & {
  /** The reaped store. */
  result: string;

  /** The store it was reaped from. */
  against: string;
};

/**
 * The rows of each table a reaped store keeps, over the deletion commit's seq
 * (`:seq`), the ACL document's id (`:acl`) and the commit's invocation and
 * authorization refs. A table not named here keeps none.
 */
const KEPT: ReadonlyMap<string, string> = new Map([
  ["commit", `seq = :seq`],
  [
    "invocation",
    `ref IN (SELECT invocation_ref FROM against."commit" WHERE seq = :seq)`,
  ],
  [
    "authorization",
    `ref IN (SELECT authorization_ref FROM against."commit" WHERE seq = :seq)`,
  ],
  [
    "revision",
    `branch = '' AND id = :acl AND scope_key = 'space' AND seq = :seq`,
  ],
  ["head", `branch = '' AND id = :acl AND scope_key = 'space'`],
  ["branch", `name = ''`],
  ["mem_store_format", `1`],
  ["mem_store_migration", `1`],
]);

/**
 * The compact-form columns of `commit`, which a reap clears: it leaves the
 * kept row's payload as text whatever form the backup holds it in, so the row
 * is compared on its text and these are left out.
 */
const COMMIT_COMPACT_COLUMNS = new Set(["digest", "reads"]);

/** The tables whose rows hold a payload cell, compared on its text. */
const PAYLOAD_TABLES = new Set(["revision", "commit"]);

/** A cell of a row read as stored. */
type Cell = string | number | Uint8Array | null;

/** A row of a payload table, by column name. */
type PayloadRow = Record<string, Cell>;

/** Whether `cell` is a blob or `NULL`, as a compact-form column holds. */
const isBlobOrNull = (cell: Cell): cell is Uint8Array | null =>
  cell === null || cell instanceof Uint8Array;

/**
 * Returns `row`, a row of `table` read as stored, in the form two stores'
 * rows are compared in: its columns in table order, each payload cell as the
 * text `store` reads it as, and without `commit`'s compact-form columns. A
 * cell of a type its column never holds is compared as stored.
 */
const comparable = (
  store: SpaceDb,
  table: string,
  columns: readonly string[],
  row: PayloadRow,
): string =>
  JSON.stringify(
    columns.filter((name) =>
      table !== "commit" || !COMMIT_COMPACT_COLUMNS.has(name)
    ).map((name) => {
      const cell = row[name] ?? null;
      if (
        table === "revision" && name === "data" &&
        !(cell instanceof Uint8Array)
      ) {
        return store.valueText(cell);
      }
      if (
        table === "commit" && (name === "original" || name === "resolution")
      ) {
        const { seq, session_id: sessionId } = row;
        const digest = row.digest ?? null;
        const reads = row.reads ?? null;
        if (
          typeof seq === "number" && typeof sessionId === "string" &&
          (typeof cell === "string" || cell instanceof Uint8Array) &&
          isBlobOrNull(digest) && isBlobOrNull(reads)
        ) {
          return name === "resolution"
            ? store.resolutionText(seq, cell)
            : store.originalText({
              seq,
              session_id: sessionId,
              original: cell,
              digest,
              reads,
            });
        }
      }
      return cell instanceof Uint8Array ? { bytes: [...cell] } : cell;
    }),
  );

/**
 * Compares the rows `result` holds of a payload table with the rows of the
 * backup that `kept` selects, each row in its {@link comparable} form.
 * Returns how many rows of the result are not among the kept rows, and how
 * many kept rows the result lacks. The backup's rows are read from the schema
 * `against` of the result's connection, and their payload cells through
 * `backup`, the backup's own connection. The result's rows are read one at a
 * time, so a result that kept the whole store is counted without being held.
 */
const comparePayloadTable = (
  result: SpaceDb,
  backup: SpaceDb,
  table: string,
  kept: string,
  parameters: Record<string, string | number>,
): { extra: number; missing: number } => {
  const columnsOf = (schema: "main" | "against") =>
    result.all<{ name: string }>(
      `SELECT name FROM pragma_table_info(?, '${schema}') ORDER BY cid`,
      table,
    ).map((column) => column.name);
  const backupColumns = columnsOf("against");
  const keptRows = new Set(
    result.all<PayloadRow>(
      `SELECT * FROM against.${quoted(table)} WHERE ${kept}`,
      parameters,
    ).map((row) => comparable(backup, table, backupColumns, row)),
  );
  const columns = columnsOf("main");
  const found = new Set<string>();
  let extra = 0;
  const rows = result.db.prepare(`SELECT * FROM main.${quoted(table)}`);
  try {
    for (const row of rows.iter() as Iterable<PayloadRow>) {
      const key = comparable(result, table, columns, row);
      if (keptRows.has(key)) found.add(key);
      else extra++;
    }
  } finally {
    rows.finalize();
  }
  return { extra, missing: keptRows.size - found.size };
};

/** The members of `parameters` that `sql` names, which is all SQLite accepts
 * for its statement. */
const parametersOf = (
  sql: string,
  parameters: { acl: string; seq: number },
): Record<string, string | number> =>
  Object.fromEntries(
    Object.entries(parameters).filter(([name]) => sql.includes(`:${name}`)),
  );

/** The quoted name of `table`, for SQL. */
const quoted = (table: string): string => `"${table.replaceAll('"', '""')}"`;

/**
 * Verifies `options.result`, a reaped store, against `options.against`, the
 * store it was reaped from: the result passes its integrity and foreign-key
 * checks, the backup's ACL document holds a deletion tombstone at the server
 * sequence, every row the reap keeps is in the result exactly as in the
 * backup, and the result holds no other row of any table, nor any table the
 * backup lacks.
 */
export function verifyReap(
  options: { result: string; against: string },
): ReapVerification {
  const started = performance.now();
  const checks: CompactionCheck[] = [];
  const check = (name: string, passed: boolean, detail: string) => {
    checks.push({ name, passed, detail });
  };
  const finish = (): ReapVerification => ({
    ok: checks.every((entry) => entry.passed),
    result: options.result,
    against: options.against,
    checks,
    elapsedMs: performance.now() - started,
  });

  const main = openSpace(options.result);
  let backup: SpaceDb | undefined;
  try {
    main.db.prepare(`ATTACH DATABASE ? AS against`).run(options.against);
    backup = openSpace(options.against);

    // 1. The file itself.
    const integrity = main.all<{ integrity_check: string }>(
      `PRAGMA integrity_check`,
    );
    check(
      "integrity_check",
      integrity.length === 1 && integrity[0].integrity_check === "ok",
      integrity.map((row) => row.integrity_check).join("; "),
    );
    const violations = main.all(`PRAGMA main.foreign_key_check`).length;
    check(
      "foreign_key_check",
      violations === 0,
      violations === 0 ? "no violations" : `${violations} violation(s)`,
    );

    // 2. The deletion, as the backup records it.
    const acl = main.all<{ id: string; seq: number; data: ValueCell }>(
      `SELECT h.id, h.seq, r.data FROM against.head h
       JOIN against.revision r ON r.branch = h.branch AND r.id = h.id
         AND r.scope_key = h.scope_key AND r.seq = h.seq
         AND r.op_index = h.op_index
       WHERE h.branch = '' AND h.scope_key = 'space'
         AND ${aclIdCondition("h.id")} AND h.op = 'set'`,
    );
    let tombstone = false;
    try {
      const data = acl.length === 1 ? backup.valueText(acl[0].data) : null;
      tombstone = data !== null &&
        isDeletionTombstone(
          (decodeStored(data) as { value?: unknown } | null)?.value,
        );
    } catch {
      tombstone = false;
    }
    check(
      "the backup's ACL document holds a deletion tombstone",
      tombstone,
      acl.length === 1
        ? `${acl[0].id} at seq ${acl[0].seq}`
        : `${acl.length} ACL documents`,
    );
    if (!tombstone) return finish();
    const { id, seq } = acl[0];
    const parameters = { acl: id, seq };

    // 3. The server sequence.
    const latest = (schema: string) =>
      main.get<{ seq: number | null }>(
        `SELECT MAX(seq) AS seq FROM ${schema}."commit"`,
      )?.seq ?? null;
    check(
      "the server sequence is the deletion commit's",
      latest("main") === seq && latest("against") === seq,
      `result ${latest("main")}, backup ${latest("against")}, deletion ${seq}`,
    );

    // 4. Every table: the kept rows identical, and nothing else.
    const tablesOf = (schema: string) =>
      new Set(
        main.all<{ name: string }>(
          `SELECT name FROM ${schema}.sqlite_master
           WHERE type = 'table' AND substr(name, 1, 7) != 'sqlite_'`,
        ).map((row) => row.name),
      );
    const resultTables = tablesOf("main");
    const backupTables = tablesOf("against");
    const lost = [...backupTables].filter((table) => !resultTables.has(table));
    check(
      "every table of the backup is in the result",
      lost.length === 0,
      lost.length === 0 ? "all present" : `missing: ${lost.join(", ")}`,
    );
    const added = [...resultTables].filter((table) => !backupTables.has(table));
    check(
      "every table of the result is in the backup",
      added.length === 0,
      added.length === 0 ? "none added" : `added: ${added.join(", ")}`,
    );
    for (const table of [...resultTables].filter((t) => backupTables.has(t))) {
      const kept = KEPT.get(table) ?? "0";
      const named = parametersOf(kept, parameters);
      // A payload table is compared on the text of its payload cells, which
      // the two stores may hold in different forms; any other table, as
      // stored.
      const { extra, missing } = PAYLOAD_TABLES.has(table)
        ? comparePayloadTable(main, backup, table, kept, named)
        : {
          extra: main.get<{ n: number }>(
            `SELECT COUNT(*) AS n FROM (
               SELECT * FROM main.${quoted(table)}
               EXCEPT SELECT * FROM against.${quoted(table)} WHERE ${kept})`,
            named,
          )!.n,
          missing: main.get<{ n: number }>(
            `SELECT COUNT(*) AS n FROM (
               SELECT * FROM against.${quoted(table)} WHERE ${kept}
               EXCEPT SELECT * FROM main.${quoted(table)})`,
            named,
          )!.n,
        };
      check(
        `${table}: only the kept rows, unchanged`,
        extra === 0 && missing === 0,
        extra === 0 && missing === 0
          ? "as kept"
          : `${extra} row(s) not kept or changed, ${missing} kept row(s) missing`,
      );
    }
    return finish();
  } catch (error) {
    check(
      "the stores can be compared",
      false,
      describeFailure(error),
    );
    return finish();
  } finally {
    main.close();
    backup?.close();
  }
}
