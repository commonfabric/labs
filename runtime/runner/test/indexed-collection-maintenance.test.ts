/**
 * Projects members into the rows an indexed collection stores, and compares
 * rows the way maintenance does before deciding whether to write them.
 */

import { expect } from "@std/expect";
import { Database } from "@db/sqlite";
import type { FabricValue } from "@commonfabric/data-model";
import { Identity } from "@commonfabric/identity";
import {
  ensureTables,
  runQuery,
  runWrite,
} from "@commonfabric/memory/sqlite/exec";
import { table } from "@commonfabric/memory/sqlite/schema";
import { StorageManager } from "@commonfabric/runner/storage/cache.deno";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import {
  defineIndexedCollections,
  indexedCollectionDescriptorOf,
  indexedKindOf,
} from "../src/builtins/indexed-collection/definition.ts";
import {
  type ColumnAffinity,
  columnAffinitySql,
  type IndexedColumnValue,
  type MemberRows,
  projectMember,
  sameMemberRows,
  storedColumnValues,
} from "../src/builtins/indexed-collection/maintenance.ts";
import { Runtime } from "../src/runtime.ts";

describe("projectMember() column values", () => {
  let storageManager: ReturnType<typeof StorageManager.emulate>;
  let runtime: Runtime;
  let space: `did:${string}:${string}`;

  beforeEach(async () => {
    const signer = await Identity.fromPassphrase(
      `indexed-collection-maintenance-${crypto.randomUUID()}`,
    );
    space = signer.did();
    storageManager = StorageManager.emulate({ as: signer });
    runtime = new Runtime({ apiUrl: new URL(import.meta.url), storageManager });
  });

  afterEach(async () => {
    await runtime?.dispose();
    await storageManager?.close();
  });

  /** Projects a member holding `value` in its one column, `flag`. */
  function project(value: FabricValue): MemberRows["values"] {
    const { tables, index } = defineIndexedCollections({
      items: { columns: { flag: "integer" } },
    });
    const declared = indexedCollectionDescriptorOf({
      id: "db",
      tables,
      index,
    })!;
    const { descriptor } = indexedKindOf(declared, "items");
    const tx = runtime.edit();
    try {
      const member = runtime.getCell(space, "member", undefined, tx);
      member.setRawUntyped({ flag: value });
      return projectMember(tx, "items", descriptor, member).values;
    } finally {
      tx.abort();
    }
  }

  it("reads a boolean as 1 or 0", () => {
    expect(project(true)).toEqual([1]);
    expect(project(false)).toEqual([0]);
  });

  it("keeps a string or a number as it is", () => {
    expect(project("true")).toEqual(["true"]);
    expect(project(0)).toEqual([0]);
  });

  it("reads anything else as null", () => {
    expect(project({ on: true })).toEqual([null]);
    expect(project([true])).toEqual([null]);
  });
});

describe("sameMemberRows()", () => {
  const rows: MemberRows = {
    kind: "items",
    member: "of:a",
    values: ["title", 1],
    relations: [["of:x", "of:y"], []],
    deps: ["of:a", "of:b"],
  };

  it("holds for rows whose references and deps differ only in order", () => {
    expect(
      sameMemberRows(rows, {
        ...rows,
        relations: [["of:y", "of:x"], []],
        deps: ["of:b", "of:a"],
      }),
    ).toBe(true);
  });

  it("does not hold for values in another order", () => {
    expect(sameMemberRows(rows, { ...rows, values: [1, "title"] })).toBe(
      false,
    );
  });

  it("does not hold for a changed value, reference, or dependency", () => {
    expect(sameMemberRows(rows, { ...rows, values: ["title", 2] })).toBe(
      false,
    );
    expect(
      sameMemberRows(rows, { ...rows, relations: [["of:x"], ["of:y"]] }),
    ).toBe(false);
    expect(
      sameMemberRows(rows, { ...rows, relations: [["of:x", "of:y"]] }),
    ).toBe(false);
    expect(sameMemberRows(rows, { ...rows, deps: ["of:a", "of:c"] })).toBe(
      false,
    );
  });
});

/** SQLite types of the columns `roundTrip()` stores a value in. */
const TYPES = ["integer", "real", "numeric", "text", "blob"] as const;

/** The affinity SQLite gives a column of each type in `TYPES`. */
const AFFINITY_OF = {
  integer: "numeric",
  real: "numeric",
  numeric: "numeric",
  text: "text",
  blob: null,
} as const satisfies Record<
  (typeof TYPES)[number],
  ColumnAffinity | null
>;

/** One value as a column of one type stores it. */
interface RoundTrip {
  /** The value stored. */
  value: IndexedColumnValue;

  /** The column's type. */
  type: (typeof TYPES)[number];

  /** The value read back. */
  stored: IndexedColumnValue;

  /** The affinity the column shows on the stored value. */
  affinity: ColumnAffinity | null;
}

/**
 * Stores each of `values` in a column of each type in `TYPES` of a SQLite
 * database opened as the memory server opens one for reading, and reads it
 * back as maintenance reads a member's rows: the value, and the affinity its
 * column shows on it.
 */
function roundTrip(values: readonly IndexedColumnValue[]): RoundTrip[] {
  const columns = TYPES.map((type) => `c_${type}`);
  const db = new Database(":memory:", { int64: true, parseJson: false });
  try {
    ensureTables(db, {
      t: table({
        at: "integer",
        ...Object.fromEntries(TYPES.map((type) => [`c_${type}`, type])),
      }),
    });
    values.forEach((value, at) =>
      runWrite(
        db,
        `INSERT INTO t (at, ${columns.join(", ")}) VALUES (?, ${
          columns.map(() => "?").join(", ")
        })`,
        [at, ...columns.map(() => value)],
      )
    );
    const rows = runQuery(
      db,
      `SELECT json_array(${columns.join(", ")}) AS value, json_array(${
        columns.map(columnAffinitySql).join(", ")
      }) AS affinity FROM t ORDER BY at`,
    );
    return rows.flatMap((row, at) => {
      const stored = JSON.parse(row.value as string) as IndexedColumnValue[];
      const affinities = JSON.parse(row.affinity as string) as (
        | ColumnAffinity
        | null
      )[];
      return TYPES.map((type, column) => ({
        value: values[at],
        type,
        stored: stored[column],
        affinity: affinities[column],
      }));
    });
  } finally {
    db.close();
  }
}

/** Describes `trip` for a list of failures. */
function describeTrip({ value, type, stored }: RoundTrip): string {
  return `${JSON.stringify(value)} in ${type}: ${JSON.stringify(stored)}`;
}

describe("columnAffinitySql()", () => {
  /** The affinities `roundTrip()` reads for `value`, by column type. */
  function affinities(value: IndexedColumnValue): Record<string, unknown> {
    return Object.fromEntries(
      roundTrip([value]).map(({ type, affinity }) => [type, affinity]),
    );
  }

  it("returns the affinity of a column holding a number, or the text of one", () => {
    expect(affinities(12)).toEqual(AFFINITY_OF);
    expect(affinities("12")).toEqual(AFFINITY_OF);
    expect(affinities(1.5)).toEqual(AFFINITY_OF);
  });

  it("returns `NULL` for text that is not the text SQLite writes for its number", () => {
    for (const value of ["abc", "012", "1e3", " 12"]) {
      expect(affinities(value).text).toBe(null);
    }
  });

  it("returns `NULL` for a number whose text SQLite reads as another number", () => {
    expect(affinities(1 / 3)).toEqual({
      integer: null,
      real: null,
      numeric: null,
      text: "text",
      blob: null,
    });
  });

  it("returns `NULL` for `null`", () => {
    expect(Object.values(affinities(null))).toEqual(TYPES.map(() => null));
  });
});

describe("storedColumnValues()", () => {
  it("returns text SQLite reads as a number as that number, for a column of numeric affinity", () => {
    const values = ["12", "+12", " 12\n", "012", "1e3", "3.0", "1.5", ".5"];

    expect(storedColumnValues(values, values.map(() => "numeric"))).toEqual([
      12,
      12,
      12,
      12,
      1000,
      3,
      1.5,
      0.5,
    ]);
  });

  it("returns zero without its sign, for a column of numeric affinity", () => {
    expect(storedColumnValues(["-0"], ["numeric"])[0]).toBe(0);
  });

  it("returns a whole number as its digits, and a fraction as its decimal text, for a column of text affinity", () => {
    const values = [12, -7, 1.5, 0.0001];

    expect(storedColumnValues(values, values.map(() => "text"))).toEqual([
      "12",
      "-7",
      "1.5",
      "0.0001",
    ]);
  });

  it("returns as it is text SQLite does not read as a number", () => {
    const values = ["12th", "0x10", "1e", ".", "", "1 2", " 12"];

    expect(storedColumnValues(values, values.map(() => "numeric")))
      .toEqual(values);
  });

  it("returns as it is a value whose stored form it does not predict", () => {
    const texts = ["9007199254740993", "1234567890123456", "1e-310", "1e309"];
    const numbers = [2 ** 60, 1 / 3, 0.00001];

    expect(storedColumnValues(texts, texts.map(() => "numeric")))
      .toEqual(texts);
    expect(storedColumnValues(numbers, numbers.map(() => "text")))
      .toEqual(numbers);
  });

  it("returns a value of the kind its column stores, or `null`, as it is", () => {
    expect(
      storedColumnValues([12, 1.5, null, "title", null], [
        "numeric",
        "numeric",
        "numeric",
        "text",
        "text",
      ]),
    ).toEqual([12, 1.5, null, "title", null]);
  });

  it("returns a value as it is for a column whose affinity is not known", () => {
    expect(storedColumnValues(["12", 12, "12"], [null, undefined]))
      .toEqual(["12", 12, "12"]);
  });

  it("returns what SQLite reads back, in a column of each type, for each value it predicts", () => {
    // Each value is given its column's affinity, which maintenance reads off
    // whatever that column held before, rather than the affinity its own
    // stored form shows.
    const predicted: IndexedColumnValue[] = [
      ...["12", "+12", " 12", "\t12\n", "\v12\r", "012", "-0", "-0.0", "0e5"],
      ...["1e3", "1E+3", "3.0", "5.", ".5", "+.5", "1.5", "-1.5e-3", "00.50"],
      ...["0.1", "123456789012345", "12345678901234.5", "1e-300"],
      ...["abc", "", "0x10", "1e", ".", "1_000", " 12", "Infinity"],
      ...[12, -7, 0, 2 ** 31, -(2 ** 31) - 1, 1.5, -2.5, 0.1, 0.0001],
      ...[99999999999999.9, 123456789.123, null],
    ];
    const wrong = roundTrip(predicted).filter((trip) =>
      !Object.is(
        storedColumnValues([trip.value], [AFFINITY_OF[trip.type]])[0],
        trip.stored,
      )
    );

    expect(wrong.map(describeTrip)).toEqual([]);
  });

  it("returns as it is, or as read back, a value some column stores in a form it does not predict", () => {
    const kept: IndexedColumnValue[] = [
      ...["9007199254740991", "9007199254740993", "1200000000000000000"],
      ...["1234567890123456", "0.1234567890123456", "1e-310", "1e309"],
      ...["1e300", "1e20"],
      ...[1 / 3, 0.00001, 2 ** 53, 2 ** 53 - 1, 123456789012345.6],
    ];
    const trips = roundTrip(kept);
    const returned = (trip: RoundTrip) =>
      storedColumnValues([trip.value], [AFFINITY_OF[trip.type]])[0];
    const wrong = trips.filter((trip) =>
      !Object.is(returned(trip), trip.value) &&
      !Object.is(returned(trip), trip.stored)
    );
    const predictedEverywhere = kept.filter((value) =>
      trips.every((trip) =>
        trip.value !== value || Object.is(returned(trip), trip.stored)
      )
    );

    expect(wrong.map(describeTrip)).toEqual([]);
    expect(predictedEverywhere).toEqual([]);
  });
});
