/**
 * Reads what an indexed collection mirrors of one member, and writes that
 * member's rows. Both halves run inside the caller's transaction: the reads
 * are ordinary cell reads, so the transaction's flow labels cover what the
 * rows are derived from, and the writes are `db.exec()` calls that commit
 * with it.
 */

import type { CfcConfClause } from "@commonfabric/memory/v2/cfc-release-authority";

import type { Cell } from "../../cell.ts";
import { portableSnapshotId } from "../../data-uri.ts";
import type { JSONSchema } from "../../builder/types.ts";
import { cfcLabelViewForCellFailClosed } from "../../cfc/label-view.ts";
import {
  cfcConfidentialityForObservationNode,
  cfcObservationFitsCeiling,
} from "../../cfc/observation.ts";

import { createSigilLinkFromParsedLink, isCellLink } from "../../link-utils.ts";
import type {
  IExtendedStorageTransaction,
  IReadActivity,
  MemorySpace,
} from "../../storage/interface.ts";
import {
  type IndexedColumnLabel,
  indexedFieldPath,
  type IndexedKindDescriptor,
  MEMBER_COLUMN,
  MEMBER_DEPS_TABLE,
  SOURCE_COLUMN,
  TARGET_COLUMN,
} from "./definition.ts";

/** A value a mirrored column holds. */
export type IndexedColumnValue = string | number | null;

/**
 * An affinity a column shows on a stored row: `numeric` for a column that
 * stores the text of a number as that number, as a column of integer, real
 * or numeric affinity does, and `text` for one that stores a number as its
 * text.
 */
export type ColumnAffinity = "numeric" | "text";

/** What a collection's tables hold, or should hold, for one member. */
export interface MemberRows {
  /** The kind the member is one of. */
  kind: string;

  /** The member's reference, as its `member_cf_link` column stores it. */
  member: string;

  /** Column values, in the kind's column order. */
  values: IndexedColumnValue[];

  /**
   * For rows read from the database, the affinity each column shows on them,
   * in the kind's column order, as `columnAffinitySql()` reads it: `null`
   * where the stored value does not show one.
   */
  affinities?: (ColumnAffinity | null)[];

  /** Referenced cells per relation, in the kind's relation order. */
  relations: string[][];

  /** Ids of the documents the values and references were read from. */
  deps: string[];
}

/** The write half of a database handle cell. */
export interface IndexedCollectionWriter {
  /** Records one SQLite write onto the handle's transaction. */
  exec(sql: string, params?: ReadonlyArray<unknown>): void;
}

/** Schema reading a relation field as cells, without reading their contents. */
const RELATION_SCHEMA = {
  type: "array",
  items: { asCell: ["cell"] },
} as const satisfies JSONSchema;

/**
 * Returns the reference `cell` is stored and looked up under: the absolute
 * link of the cell it resolves to, holding its space, id, scope and path and
 * nothing else. Two references to one cell therefore agree, whatever each
 * was reached through and whatever else its link carries.
 */
export function memberKeyOf(cell: Cell<unknown>): string {
  return keyOfLink(cell.resolveAsCell());
}

/**
 * Returns every reference `cell` may be stored under: the one it resolves to,
 * and its own where that differs. A member added by the transaction that
 * created it is stored under its own until its first re-read.
 */
export function memberKeysOf(cell: Cell<unknown>): string[] {
  return [...new Set([memberKeyOf(cell), keyOfLink(cell)])];
}

/** Helper for the key functions, which encodes the address of `cell`. */
function keyOfLink(cell: Cell<unknown>): string {
  const { id, space, scope, path } = cell.getAsNormalizedFullLink();
  return JSON.stringify(
    createSigilLinkFromParsedLink(
      { id: portableSnapshotId(id), space, scope, path },
      { includeSchema: false },
    ),
  );
}

/**
 * Reads the fields of `member` that `descriptor` mirrors through `tx`, and
 * returns the rows they amount to for a member of `kind`. A column field
 * holding anything but a string, a finite number, or a boolean reads as
 * `null`; a boolean reads as `0` or `1`. A relation field holds a list of
 * cell references, in which a repeated one counts once, or a single
 * reference, or nothing. It holds a list when the value its links lead to is
 * one. Otherwise it holds a reference when it stores a link, whatever the
 * cell that link names holds. A write redirect is an alias rather than a
 * reference: the field holds what the cell it leads to holds, so a field
 * aliasing the cell a derivation writes, as a piece's result does, holds
 * nothing until the derivation has run. A field that is absent, on a member
 * or anywhere along a nested path, reads as `null` or as empty. `deps` names
 * every document the reads touched, the member's own included, and so the
 * document of the cell an alias leads to: a derivation that writes that cell
 * later has the member read again.
 *
 * Throws when a read reaches a value stored per user or per session: the
 * collection's database is shared by every reader of its space, and such a
 * value differs by who reads it. Throws as well when a mirrored value carries
 * confidentiality that its column's declared label does not cover, or that
 * exceeds the column's declared ceiling: a row holds no label but the one its
 * column declares, so storing the value would drop what it carries. A
 * relation declares no label, so a relation field carrying any is refused.
 */
export function projectMember(
  tx: IExtendedStorageTransaction,
  kind: string,
  descriptor: IndexedKindDescriptor,
  member: Cell<unknown>,
): MemberRows {
  const firstRead = countReads(tx);
  const bound = member.withTx(tx);
  const resolved = bound.resolveAsCell();
  const field = (name: string): Cell<unknown> =>
    indexedFieldPath(descriptor, name).reduce<Cell<unknown>>(
      (cell, key) => (cell as Cell<Record<string, unknown>>).key(key),
      resolved,
    );
  // A mirrored value is bound as a bare scalar, which carries no label of
  // its own into the database, so what it carries is measured here against
  // the label its column declares. Nothing is measured where no gate could
  // act on the result.
  const labeled = tx.getCfcState().enforcementMode !== "disabled";
  const values = descriptor.columns.map((name) => {
    const cell = field(name);
    if (labeled) assertLabelKept(name, cell, descriptor.labels[name]);
    return toColumnValue(cell.get());
  });
  const relations = descriptor.relations.map((name) => {
    if (labeled) assertLabelKept(name, field(name), undefined);
    const targets = field(name).asSchema(RELATION_SCHEMA).get() as unknown;
    if (Array.isArray(targets)) {
      const keys = new Set<string>();
      for (const target of targets as Cell<unknown>[]) {
        keys.add(memberKeyOf(target.withTx(tx)));
      }
      return [...keys];
    }
    // A field that is not a list holds one reference, or nothing. Reading it
    // to its write target follows the aliases and stops at a link stored as
    // a value, which is the reference whatever the cell it names holds.
    const single = field(name);
    return isCellLink(single.getRaw({ lastNode: "writeRedirect" }))
      ? [memberKeyOf(single)]
      : [];
  });
  const deps = new Set<string>([
    bound.getAsNormalizedFullLink().id,
    resolved.getAsNormalizedFullLink().id,
  ]);
  for (const read of readsFrom(tx, firstRead)) {
    if (read.scope === "user" || read.scope === "session") {
      throw new TypeError(
        `an indexed collection cannot mirror a value stored per ${read.scope}`,
      );
    }
    deps.add(read.id);
  }
  return {
    kind,
    member: memberKeyOf(resolved),
    values,
    relations,
    deps: [...deps],
  };
}

/** Cause of the document that names a collection's last maintenance write. */
const REVISION_CAUSE = "indexed-collection-revision";

/**
 * The cell that names the last write maintenance made to the collection
 * whose database is `id`. A document of its own, because the collection's
 * handle is read by every handler that adds to the collection: a revision
 * kept on the handle would make each of those handlers lose its commit to
 * maintenance running beside it.
 */
export function maintenanceRevisionCell(
  runtime: {
    getCell<T>(
      space: MemorySpace,
      cause: unknown,
      schema?: JSONSchema,
      tx?: IExtendedStorageTransaction,
    ): Cell<T>;
  },
  space: MemorySpace,
  id: string,
  tx?: IExtendedStorageTransaction,
): Cell<string> {
  return runtime.getCell<string>(
    space,
    { [REVISION_CAUSE]: id },
    undefined,
    tx,
  );
}

/** What tells this process's maintenance revisions from another's. */
const REVISION_ORIGIN = crypto.randomUUID();

let revisionCount = 0;

/**
 * Returns a maintenance revision no write has carried. Not a count read from
 * the cell and advanced: a transaction that is run again would then write the
 * value its first attempt wrote, and a query that asked at that value, before
 * the rows were there, would take itself to be current.
 */
export function nextMaintenanceRevision(): string {
  return `${REVISION_ORIGIN}:${++revisionCount}`;
}

/**
 * Returns the SQL expression reading the affinity the column `column` shows
 * on a row: `numeric` where the row holds a number equal to its own text,
 * `text` where it holds text equal to the number it reads as, and `NULL`
 * otherwise. The text and the number are built with no affinity of their
 * own, and comparing the column with such an operand applies the column's
 * affinity to it, as storing a value in the column does. So the first holds
 * in a column of integer, real or numeric affinity and the second in one of
 * text affinity. Neither holds in a column of blob affinity, which converts
 * nothing, nor for a number whose text, which SQLite writes with 15
 * significant digits, reads as another number, nor for text other than the
 * text SQLite writes for the number it reads as.
 *
 * A column keeps the type it was created with when a declaration gives it
 * another, so its affinity is read off a stored value rather than the
 * declaration.
 */
export function columnAffinitySql(column: string): string {
  const name = quote(column);
  return `CASE WHEN ${name} IS NOT (CAST(${name} AS TEXT) || '') ` +
    `OR ${name} IS NOT (CAST(${name} AS NUMERIC) + 0) THEN NULL ` +
    `WHEN typeof(${name}) = 'text' THEN 'text' ` +
    `WHEN typeof(${name}) IN ('integer', 'real') THEN 'numeric' END`;
}

/**
 * Text SQLite reads as a number, capturing the literal it reads: whitespace,
 * then an optional sign and decimal digits with an optional fraction and an
 * optional exponent, then whitespace. Hexadecimal is not read as a number.
 */
const NUMBER_TEXT_RE =
  /^[ \t\n\v\f\r]*([+-]?(?=\.?\d)\d*(?:\.\d*)?(?:[eE][+-]?\d+)?)[ \t\n\v\f\r]*$/;

/** Significant digits SQLite writes the text of a real number with. */
const REAL_TEXT_DIGITS = 15;

/** The smallest number a JavaScript number holds at full precision. */
const SMALLEST_NORMAL_NUMBER = 2 ** -1022;

/**
 * Returns `values` as their columns store them, given the affinity each
 * column showed on the member's stored row, at the position of its value.
 * Rows read back from the database hold the stored form, so a member's rows
 * are compared in it, or a re-read would find a difference where nothing
 * changed and write the row again.
 *
 * A value is converted only where the conversion gives the value read back.
 * In a column of `numeric` affinity, text of a number with at most 15
 * significant digits becomes that number, unless it is a whole number past
 * ±(2^53 - 1), or a number so close to zero that a JavaScript number does
 * not hold it at full precision. In a column of `text` affinity, a whole
 * number within ±(2^53 - 1) becomes its digits, and a fraction with at most
 * 15 significant digits, from 10^-4 up to 10^15, its decimal text. Any other
 * value is returned as it is, as is every value of a column whose affinity
 * is not known. Such a value, where its column stores it in another form,
 * compares as changed, which costs each re-read one write of an unchanged
 * row and never a wrong value.
 */
export function storedColumnValues(
  values: readonly IndexedColumnValue[],
  affinities: readonly (ColumnAffinity | null | undefined)[],
): IndexedColumnValue[] {
  return values.map((value, at) => {
    const affinity = affinities[at];
    if (affinity === "numeric" && typeof value === "string") {
      return storedNumberOf(value) ?? value;
    }
    if (affinity === "text" && typeof value === "number") {
      return storedTextOf(value) ?? value;
    }
    return value;
  });
}

/**
 * Helper for `storedColumnValues()`, which returns the number a column of
 * numeric affinity stores `text` as, where that is the number read back, and
 * `undefined` otherwise.
 */
function storedNumberOf(text: string): number | undefined {
  const literal = NUMBER_TEXT_RE.exec(text)?.[1];
  if (literal === undefined) return undefined;
  const digits = significantDigits(literal);
  // Zero is stored without its sign.
  if (digits === 0) return 0;
  if (digits > REAL_TEXT_DIGITS) return undefined;
  const number = Number(literal);
  if (!(Math.abs(number) >= SMALLEST_NORMAL_NUMBER)) return undefined;
  if (!Number.isFinite(number)) return undefined;
  if (Number.isInteger(number) && !Number.isSafeInteger(number)) {
    return undefined;
  }
  return number;
}

/**
 * Helper for `storedColumnValues()`, which returns the text a column of text
 * affinity stores `number` as, where that is the text read back, and
 * `undefined` otherwise. SQLite writes a whole number with its digits, and a
 * fraction rounded to 15 significant digits, in decimal from 10^-4 up to
 * 10^15. That is the text JavaScript writes for a fraction in that range
 * that has no more digits.
 */
function storedTextOf(number: number): string | undefined {
  if (Number.isSafeInteger(number)) return String(number);
  const magnitude = Math.abs(number);
  if (!(magnitude >= 1e-4 && magnitude < 1e15)) return undefined;
  const text = String(number);
  return significantDigits(text) <= REAL_TEXT_DIGITS ? text : undefined;
}

/**
 * Helper for the conversions, which counts the significant digits of the
 * decimal literal `literal`: the digits before its exponent, less leading
 * and trailing zeros.
 */
function significantDigits(literal: string): number {
  return literal.replace(/[eE].*$/, "").replace(/\D/g, "")
    .replace(/^0+/, "").replace(/0+$/, "").length;
}

/**
 * Whether `next` holds what `previous` holds. References and dependencies
 * compare as sets, since a table returns its rows in no fixed order.
 */
export function sameMemberRows(
  previous: MemberRows,
  next: MemberRows,
): boolean {
  return sameList(previous.values, next.values) &&
    previous.relations.length === next.relations.length &&
    previous.relations.every((targets, at) =>
      sameSet(targets, next.relations[at])
    ) &&
    sameSet(previous.deps, next.deps);
}

/**
 * Writes `rows` as the rows of a member being added, over whatever `db` holds
 * for it.
 */
export function addMemberRows(
  db: IndexedCollectionWriter,
  descriptor: IndexedKindDescriptor,
  rows: MemberRows,
): void {
  const columns = [MEMBER_COLUMN, ...descriptor.columns].map(quote);
  db.exec(
    `INSERT INTO ${quote(descriptor.table)} (${columns.join(", ")}) VALUES (${
      columns.map(() => "?").join(", ")
    }) ON CONFLICT (${quote(MEMBER_COLUMN)}) ${onConflict(descriptor)}`,
    [rows.member, ...rows.values],
  );
  writeOwnedRows(db, descriptor, rows);
}

/**
 * Brings the rows `db` holds for a member up to `rows`, given that it holds
 * `previous` now: a table whose part is unchanged is left alone. Every
 * statement applies only while the member's row is there when it commits, so
 * a member removed since `previous` was read stays removed.
 */
export function refreshMemberRows(
  db: IndexedCollectionWriter,
  descriptor: IndexedKindDescriptor,
  rows: MemberRows,
  previous: MemberRows,
): void {
  if (
    descriptor.columns.length > 0 && !sameList(previous.values, rows.values)
  ) {
    db.exec(
      `UPDATE ${quote(descriptor.table)} SET ${
        descriptor.columns.map((name) => `${quote(name)} = ?`).join(", ")
      } WHERE ${quote(MEMBER_COLUMN)} = ?`,
      [...rows.values, rows.member],
    );
  }
  writeOwnedRows(db, descriptor, rows, previous);
}

/**
 * Moves the rows `db` holds under the reference `from` to `rows.member`,
 * bringing them up to `rows`. Nothing is written unless a member is stored
 * under `from` when the statements commit.
 */
export function moveMemberRows(
  db: IndexedCollectionWriter,
  descriptor: IndexedKindDescriptor,
  from: string,
  rows: MemberRows,
): void {
  const columns = [MEMBER_COLUMN, ...descriptor.columns].map(quote);
  db.exec(
    `INSERT INTO ${quote(descriptor.table)} (${columns.join(", ")}) SELECT ${
      columns.map(() => "?").join(", ")
    } WHERE EXISTS (${memberExists(descriptor)}) ON CONFLICT (${
      quote(MEMBER_COLUMN)
    }) ${onConflict(descriptor)}`,
    [rows.member, ...rows.values, from],
  );
  writeOwnedRows(db, descriptor, rows);
  deleteMemberRows(db, rows.kind, descriptor, from);
}

/**
 * Deletes every row `db` holds for the member of `kind` stored under
 * `member`.
 */
export function deleteMemberRows(
  db: IndexedCollectionWriter,
  kind: string,
  descriptor: IndexedKindDescriptor,
  member: string,
): void {
  db.exec(
    `DELETE FROM ${quote(descriptor.table)} WHERE ${quote(MEMBER_COLUMN)} = ?`,
    [member],
  );
  for (const name of descriptor.relations) {
    db.exec(
      `DELETE FROM ${quote(descriptor.relationTables[name])} WHERE ${
        quote(SOURCE_COLUMN)
      } = ?`,
      [member],
    );
  }
  db.exec(
    `DELETE FROM ${quote(MEMBER_DEPS_TABLE)} WHERE kind = ? AND ${
      quote(MEMBER_COLUMN)
    } = ?`,
    [kind, member],
  );
}

/** Subquery selecting the row of the member bound as its one parameter. */
function memberExists(descriptor: IndexedKindDescriptor): string {
  return `SELECT 1 FROM ${quote(descriptor.table)} WHERE ${
    quote(MEMBER_COLUMN)
  } = ?`;
}

/** Helper for the row writers, which returns a member row's conflict clause. */
function onConflict(descriptor: IndexedKindDescriptor): string {
  return descriptor.columns.length === 0
    ? "DO NOTHING"
    : `DO UPDATE SET ${
      descriptor.columns.map((name) =>
        `${quote(name)} = excluded.${quote(name)}`
      ).join(", ")
    }`;
}

/**
 * Helper for the row writers, which replaces the relation and dependency
 * rows of `rows.member`, leaving alone each table whose part of `previous` is
 * unchanged. The rows are inserted only while the member's own row exists.
 * The values travel as one JSON list, so a statement's size does not grow
 * with their number.
 */
function writeOwnedRows(
  db: IndexedCollectionWriter,
  descriptor: IndexedKindDescriptor,
  rows: MemberRows,
  previous?: MemberRows,
): void {
  const exists = memberExists(descriptor);
  descriptor.relations.forEach((name, at) => {
    if (
      previous !== undefined &&
      sameSet(previous.relations[at] ?? [], rows.relations[at])
    ) {
      return;
    }
    const relation = quote(descriptor.relationTables[name]);
    db.exec(
      `DELETE FROM ${relation} WHERE ${quote(SOURCE_COLUMN)} = ?`,
      [rows.member],
    );
    if (rows.relations[at].length === 0) return;
    db.exec(
      `INSERT INTO ${relation} (${quote(SOURCE_COLUMN)}, ${
        quote(TARGET_COLUMN)
      }) SELECT ?, value FROM json_each(?) WHERE EXISTS (${exists})`,
      [rows.member, JSON.stringify(rows.relations[at]), rows.member],
    );
  });
  if (previous !== undefined && sameSet(previous.deps, rows.deps)) return;
  db.exec(
    `DELETE FROM ${quote(MEMBER_DEPS_TABLE)} WHERE kind = ? AND ${
      quote(MEMBER_COLUMN)
    } = ?`,
    [rows.kind, rows.member],
  );
  db.exec(
    `INSERT INTO ${quote(MEMBER_DEPS_TABLE)} (kind, ${
      quote(MEMBER_COLUMN)
    }, doc) SELECT ?, ?, value FROM json_each(?) WHERE EXISTS (${exists})`,
    [rows.kind, rows.member, JSON.stringify(rows.deps), rows.member],
  );
}

/**
 * Helper for `projectMember()`, which throws unless the confidentiality the
 * value of `cell` carries is covered by `label`, the label its column
 * declares.
 */
function assertLabelKept(
  name: string,
  cell: Cell<unknown>,
  label: IndexedColumnLabel | undefined,
): void {
  const view = cfcLabelViewForCellFailClosed(cell);
  const carried = view === undefined
    ? []
    : cfcConfidentialityForObservationNode({ labelView: view });
  if (carried.length === 0) return;
  const declared = label?.confidentiality as
    | readonly CfcConfClause[]
    | undefined;
  const ceiling = label?.maxConfidentiality as
    | readonly CfcConfClause[]
    | undefined;
  if (
    declared === undefined || declared.length === 0 ||
    !cfcObservationFitsCeiling(carried, declared) ||
    !cfcObservationFitsCeiling(carried, ceiling)
  ) {
    throw new TypeError(
      `an indexed collection cannot mirror \`${name}\`: its value carries ` +
        "confidentiality that the column's declared `ifc` does not cover",
    );
  }
}

/** Helper for `projectMember()`, which maps a field value to a column value. */
function toColumnValue(value: unknown): IndexedColumnValue {
  if (typeof value === "string") return value;
  if (typeof value === "number") return Number.isFinite(value) ? value : null;
  if (typeof value === "boolean") return value ? 1 : 0;
  return null;
}

/**
 * Number of reads `tx` has journaled so far. A log kept as an array is asked
 * for its length. A member is read once per `add()`, and a handler may add
 * thousands of members in one transaction, so counting the entries one by one
 * would cost each member the reads of every member before it.
 */
function countReads(tx: IExtendedStorageTransaction): number {
  const log = tx.tx.getReadActivities?.() ?? [];
  if (Array.isArray(log)) return log.length;
  let count = 0;
  for (const _read of log) count++;
  return count;
}

/**
 * The reads `tx` has journaled from position `first` on. On a log kept as an
 * array, none of the entries before `first` is visited.
 */
function* readsFrom(
  tx: IExtendedStorageTransaction,
  first: number,
): Iterable<IReadActivity> {
  const log = tx.tx.getReadActivities?.() ?? [];
  if (Array.isArray(log)) {
    for (let at = first; at < log.length; at++) yield log[at];
    return;
  }
  let position = 0;
  for (const read of log) {
    if (position++ >= first) yield read;
  }
}

function sameList(a: readonly unknown[], b: readonly unknown[]): boolean {
  return a.length === b.length && a.every((value, at) => value === b[at]);
}

function sameSet(a: readonly string[], b: readonly string[]): boolean {
  if (a.length !== b.length) return false;
  const members = new Set(a);
  return b.every((value) => members.has(value));
}

/** Quotes an identifier the collection's declaration already validated. */
function quote(identifier: string): string {
  return `"${identifier}"`;
}
