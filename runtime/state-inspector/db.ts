// Read-only access to a memory v2 space SQLite file.
//
// Everything here is offline and side-effect free: we open the durable store
// the server already wrote and never mutate it — the durable store is the
// flight recorder (see README.md).

import { type BindValue, Database, type Statement } from "@db/sqlite";
import {
  type ValueCell,
  ValueStore,
} from "@commonfabric/memory/v2/value-store";
import {
  CommitRecords,
  resolutionText,
  type StoredCommitCells,
} from "@commonfabric/memory/v2/commit-record";

export type { StoredCommitCells, ValueCell };

export interface CommitRow {
  seq: number;
  branch: string;
  session_id: string;
  local_seq: number;
  invocation_ref: string | null;
  authorization_ref: string | null;

  /** The payload as stored: text, or the compact form's tagged blob. */
  original: string | Uint8Array;

  /** The resolution as stored: text, or the compact form's tagged blob. */
  resolution: string | Uint8Array;

  created_at: string;
}

export interface RevisionRow {
  branch: string;
  id: string;
  scope_key: string;
  seq: number;
  op_index: number;
  op: string;
  data: ValueCell;
  commit_seq: number;
}

export interface BranchRow {
  name: string;
  parent_branch: string | null;
  fork_seq: number | null;
  created_seq: number;
  head_seq: number;
  status: string;
}

export interface SpaceDb {
  readonly db: Database;
  readonly path: string;

  /**
   * The first row `sql` yields for `params`, or undefined when it yields none.
   *
   * The statement is prepared once per SQL text and reused for the life of the
   * space, which is what a read issued once per entity needs: one prepared per
   * call stays alive until the database closes, a few KB each, and a
   * space-wide walk issues millions. The statement never leaves this object,
   * because one used after it is finalized, or after its database closes,
   * crashes the process rather than throwing — so a read after `close` is
   * refused here with an error instead.
   */
  get<T extends object>(sql: string, ...params: BindValue[]): T | undefined;

  /** Every row `sql` yields for `params`, prepared as {@link get} prepares. */
  all<T extends object>(sql: string, ...params: BindValue[]): T[];

  /**
   * The text a `revision.data` or `snapshot.value` cell stands for: the cell
   * itself where the row holds text, and the text of the stored value where
   * it holds a value id. A cell that cannot be read back, such as a value id
   * with no stored value, reads as text that says why, which decodes as no
   * payload does.
   */
  valueText(cell: ValueCell): string | null;

  /**
   * The text of a `commit` row's `original`, whichever form the row holds it
   * in. `cells` are the row's cells that {@link commitCells} selects. A row
   * that cannot be read back, such as a hollowed row whose marker names no
   * compaction commit, reads as text that says why.
   */
  originalText(cells: StoredCommitCells): string;

  /**
   * The text of `cell`, the `resolution` cell of the `commit` row at `seq`,
   * whichever form the row holds it in.
   */
  resolutionText(seq: number, cell: string | Uint8Array): string;

  /**
   * The SQL column list that selects, from a `commit` row, the cells
   * {@link originalText} reads: `seq`, `session_id`, `original`, `digest`
   * and `reads`, each read from `alias` when the statement gives the table
   * one. A store from before the compact form has no `digest` or `reads`
   * column, and the list selects `NULL` under each of those names.
   */
  commitCells(alias?: string): string;

  close(): void;
}

/** Open a space DB read-only. Safe against stale (and, best-effort, live) files. */
export function openSpace(path: string): SpaceDb {
  const db = new Database(path, { readonly: true });
  shimScopeKey(db);
  const payloads = payloadReaders(db);
  const commitColumns = new Set(columnNames(db, "commit"));
  const statements = new Map<string, Statement>();
  let closed = false;
  const statement = (sql: string): Statement => {
    if (closed) throw new Error(`The space at ${path} is closed.`);
    let stmt = statements.get(sql);
    if (stmt === undefined) statements.set(sql, stmt = db.prepare(sql));
    return stmt;
  };
  return {
    db,
    path,
    get: <T extends object>(sql: string, ...params: BindValue[]) =>
      statement(sql).get<T>(...params),
    all: <T extends object>(sql: string, ...params: BindValue[]) =>
      statement(sql).all<T>(...params),
    valueText: (cell) => unreadableAsText(() => payloads.valueText(cell)),
    originalText: (cells) =>
      unreadableAsText(() => payloads.originalText(cells)),
    resolutionText: (seq, cell) =>
      unreadableAsText(() => resolutionText(cell, seq)),
    commitCells: (alias) => {
      const from = alias === undefined ? "" : `${alias}.`;
      return [
        ...["seq", "session_id", "original"].map((name) => `${from}${name}`),
        ...["digest", "reads"].map((name) =>
          commitColumns.has(name) ? `${from}${name}` : `NULL AS ${name}`
        ),
      ].join(", ");
    },
    close: () => {
      if (closed) return;
      closed = true;
      for (const stmt of statements.values()) stmt.finalize();
      statements.clear();
      payloads.close();
      db.close();
    },
  };
}

/** What reads the payload cells of one store as text. */
type PayloadReaders = {
  /** The text a `revision.data` or `snapshot.value` cell stands for. */
  valueText(cell: ValueCell): string | null;

  /** The text of a `commit` row's `original`. */
  originalText(cells: StoredCommitCells): string;

  /** Releases what the readers hold on the connection. */
  close(): void;
};

/**
 * Returns the readers for the store `db` opens. A store whose rows may be in
 * the compact form (one holding `mem_value_object`) is read through the
 * engine's own value store and commit records, over the same connection, so
 * the inspector reads a row as the engine does. Any other store holds text,
 * and a cell of it in another form throws.
 */
function payloadReaders(db: Database): PayloadReaders {
  if (!tableNames(db).includes("mem_value_object")) {
    return {
      valueText: (cell) => {
        if (typeof cell !== "number") return cell;
        throw new Error(
          `The cell holds the value id ${cell}, and the store has no stored values.`,
        );
      },
      originalText: ({ seq, original }) => {
        if (typeof original === "string") return original;
        throw new Error(
          `Commit ${seq} holds its \`original\` in the compact form, and the store has no stored values.`,
        );
      },
      close: () => {},
    };
  }
  const values = new ValueStore(db);
  const commits = new CommitRecords(db, values);
  return {
    valueText: (cell) => values.rowText(cell),
    originalText: (cells) => commits.originalText(cells),
    close: () => {
      commits.close();
      values.close();
    },
  };
}

/** What `read` returns, or text naming why it threw. */
function unreadableAsText<T>(read: () => T): T | string {
  try {
    return read();
  } catch (error) {
    return `unreadable: ${error instanceof Error ? error.message : error}`;
  }
}

/** The names of the columns of `table`, or none when the store lacks it. */
function columnNames(db: Database, table: string): string[] {
  const statement = db.prepare(`SELECT name FROM pragma_table_info(?)`);
  try {
    return statement.all<{ name: string }>(table).map(({ name }) => name);
  } finally {
    statement.finalize();
  }
}

/**
 * Older space DBs predate the per-scope `scope_key` column (added with
 * PerUser/PerSession scopes) on `revision` AND `snapshot`. Every scope-aware
 * query filters `scope_key = …`, so on those DBs we shim the column with a TEMP
 * VIEW that shadows the table and supplies a constant `'space'` scope. Temp
 * objects are writable even on a READONLY main DB and take name-resolution
 * precedence over the real table, so all existing queries work unchanged.
 */
function shimScopeKey(db: Database): void {
  const lacksScopeKey = (table: string): boolean =>
    !db
      .prepare(
        `SELECT 1 FROM pragma_table_info(?) WHERE name = 'scope_key'`,
      )
      .get<{ 1: number }>(table);
  const tableExists = (table: string): boolean =>
    !!db
      .prepare(
        "SELECT 1 FROM sqlite_master WHERE type='table' AND name = ?",
      )
      .get<{ 1: number }>(table);

  if (lacksScopeKey("revision")) {
    db.exec(
      `CREATE TEMP VIEW revision AS
         SELECT branch, id, 'space' AS scope_key, seq, op_index, op, data, commit_seq
         FROM main.revision`,
    );
  }
  // The snapshot table is optional and, on the same legacy DBs, also lacks
  // scope_key — shim it too so the snapshot-base read doesn't hit a missing
  // column (it would otherwise throw on a pre-scope_key DB that has snapshots).
  if (tableExists("snapshot") && lacksScopeKey("snapshot")) {
    db.exec(
      `CREATE TEMP VIEW snapshot AS
         SELECT branch, id, 'space' AS scope_key, seq, value FROM main.snapshot`,
    );
  }
  // The head table of the same legacy DBs lacks scope_key as well, and the
  // ones from before the current-op migration lack `op` too; a reader that
  // joins head to revision by instance needs the column on both sides. The
  // view carries `op` only where the table has it, so a reader of a store
  // that never had the column meets the same absence it would meet unshimmed.
  if (tableExists("head") && lacksScopeKey("head")) {
    const hasOp = !!db
      .prepare(`SELECT 1 FROM pragma_table_info('head') WHERE name = 'op'`)
      .get<{ 1: number }>();
    db.exec(
      `CREATE TEMP VIEW head AS
         SELECT branch, id, 'space' AS scope_key, seq, op_index${
        hasOp ? ", op" : ""
      }
         FROM main.head`,
    );
  }
}

export function tableNames(db: Database): string[] {
  return db
    .prepare(
      "SELECT name FROM sqlite_master WHERE type='table' ORDER BY name",
    )
    .all<{ name: string }>()
    .map((r) => r.name);
}

/**
 * The scheduler basis index (serving-loop.md §3b) is the only durable
 * scheduler state besides the watermark machinery. It exists on every
 * migrated store but may be absent on a pre-migration snapshot, so the
 * autopsy core degrades gracefully.
 */
export function hasSchedulerBasisTable(db: Database): boolean {
  return tableNames(db).includes("scheduler_basis");
}
