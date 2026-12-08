/**
 * Holds one requirement to every form a transaction's writes can take: a
 * path a schema makes a requirement of is written by a write at the path, by
 * a write above it that puts a value there or takes one away, and by a write
 * of the whole document, whichever call made the write and however many
 * writes the transaction split it into. Each form runs against a field, a
 * field of a nested record, the members of a list, the entries of a record
 * and a field of each member of a list under `writeAuthorizedBy`, and the
 * forms that create a document run against an exact-copy claim and a
 * required-integrity floor as well.
 */

import { expect } from "@std/expect";

import type { FabricValue } from "@commonfabric/data-model";
import { Identity } from "@commonfabric/identity";
import { describe, it } from "@commonfabric/test-support/test";

import type { JSONSchema } from "../../src/builder/types.ts";
import type { Cell } from "../../src/cell.ts";
import {
  loadStoredCfcEnvelope,
  prepareBoundaryCommit,
} from "../../src/cfc/prepare.ts";
import type { NormalizedFullLink } from "../../src/link-types.ts";
import { getValueAtPath } from "../../src/path-utils.ts";
import { Runtime } from "../../src/runtime.ts";
import { StorageManager } from "../../src/storage/cache.deno.ts";
import { commitReadActivities } from "../../src/storage/commit-read-activities.ts";
import {
  setCfcImplementationIdentity,
  setCfcTrustSnapshot,
} from "../../src/storage/extended-storage-transaction.ts";
import type { IExtendedStorageTransaction } from "../../src/storage/interface.ts";
import { getTransactionReadActivities } from "../../src/storage/transaction-inspection.ts";

const signer = await Identity.fromPassphrase("cfc-protected-path-write-shapes");

/** A string only the `trusted` builtin may write. */
const guarded = {
  type: "string",
  ifc: { writeAuthorizedBy: ["trusted"] },
} as const satisfies JSONSchema;

/** A document with one guarded position of each kind, and a free field. */
const schema = {
  type: "object",
  properties: {
    title: { type: "string" },
    note: guarded,
    nested: { type: "object", properties: { inner: guarded } },
    notes: { type: "array", items: guarded },
    byName: { type: "object", additionalProperties: guarded },
    items: {
      type: "array",
      items: { type: "object", properties: { note: guarded } },
    },
  },
} as const satisfies JSONSchema;

/** One kind of guarded position. */
type Kind = {
  /** The field of the document that holds the position, or is it. */
  field: "note" | "nested" | "notes" | "byName" | "items";

  /** What the field holds when the position holds `text`. */
  holding: (text: string) => FabricValue;

  /** What the field holds when the position holds nothing. */
  empty: FabricValue;

  /** The refusal a write of the position by another writer gets. */
  refusal: string;

  /**
   * The path, beneath the field, of the member that holds the position where
   * the field holds `holding()`, for a kind whose position is in a member.
   */
  member?: readonly string[];

  /**
   * Whether the refusals of the kind's writes name more than one path:
   * `set()` stores each record of a list as a document of its own, and the
   * refusal of a write there names the path within that document.
   */
  severalPaths?: true;
};

const REFUSAL = "cfc-verdict: writeAuthorizedBy requires a trusted builtin " +
  "identity at ";

const kinds: Record<string, Kind> = {
  "a field": {
    field: "note",
    holding: (text) => text,
    empty: undefined,
    refusal: `${REFUSAL}/note`,
  },
  "a field of a nested record": {
    field: "nested",
    holding: (text) => ({ inner: text }),
    empty: {},
    refusal: `${REFUSAL}/nested/inner`,
  },
  "a member of a list": {
    field: "notes",
    holding: (text) => [text],
    empty: [],
    refusal: `${REFUSAL}/notes/*`,
    member: ["0"],
  },
  "an entry of a record": {
    field: "byName",
    holding: (text) => ({ k: text }),
    empty: {},
    refusal: `${REFUSAL}/byName/*`,
    member: ["k"],
  },
  "a field of a member of a list": {
    field: "items",
    holding: (text) => [{ note: text }],
    empty: [],
    refusal: `${REFUSAL}/items/*/note`,
    member: ["0"],
    severalPaths: true,
  },
};

/**
 * The distinct `reasons` with the path left off each writer refusal, for a
 * write whose refusal names the member it wrote where another form of the
 * same write names every member.
 */
const withoutPaths = (reasons: string[]): string[] => [
  ...new Set(
    reasons.map((reason) => reason.startsWith(REFUSAL) ? REFUSAL : reason),
  ),
];

/** What a case writes with: the transaction, and the document two ways. */
type Writer = {
  tx: IExtendedStorageTransaction;

  /** The document as a cell under the schema of the case. */
  cell: Cell<Record<string, FabricValue>>;

  /** The document's address, for a write the transaction makes directly. */
  address: NormalizedFullLink;

  /** Records the schema for the document, as a write through `cell` does. */
  declare: () => void;
};

/**
 * The reasons `prepareBoundaryCommit()` returns for `write`, made by a
 * transaction of no named writer to a document that holds `stored`, or to one
 * that does not exist where `stored` is `undefined`. The document answers to
 * `declared`, in a runtime that enforces the write floor. The preparation is
 * handed what `prepared` returns for the transaction, and `observe` is handed
 * the transaction and the document's address once it is prepared.
 */
async function refusals(
  stored: FabricValue,
  write: (writer: Writer) => void,
  declared: JSONSchema = schema,
  prepared: (tx: IExtendedStorageTransaction) => IExtendedStorageTransaction = (
    tx,
  ) => tx,
  observe?: (
    tx: IExtendedStorageTransaction,
    address: NormalizedFullLink,
  ) => void,
): Promise<string[]> {
  const storageManager = StorageManager.emulate({ as: signer });
  const runtime = new Runtime({
    apiUrl: new URL("https://example.com"),
    storageManager,
    cfcEnforcementMode: "enforce-explicit",
    cfcWriteFloor: "enforce",
  });
  try {
    if (stored !== undefined) {
      const seed = runtime.edit();
      runtime.getCell<FabricValue>(signer.did(), "document", undefined, seed)
        .setRaw(stored);
      expect((await seed.commit().settled).error).toBeUndefined();
    }
    const tx = runtime.edit();
    try {
      const cell = runtime.getCell<Record<string, FabricValue>>(
        signer.did(),
        "document",
        declared,
        tx,
      );
      const address = cell.getAsNormalizedFullLink();
      write({
        tx,
        cell,
        address,
        declare: () =>
          tx.recordCfcWritePolicyInput({
            kind: "schema",
            target: address,
            schema: declared,
          }),
      });
      const reasons = [...prepareBoundaryCommit(prepared(tx))];
      observe?.(tx, address);
      return reasons;
    } finally {
      tx.abort();
    }
  } finally {
    await runtime.dispose();
    await storageManager.close();
  }
}

/**
 * What a commit of `write` leaves, made by a transaction of no named writer
 * to a document stored with `stored` and no envelope: the commit's error, if
 * any, and whether the document then stores an envelope. The document answers
 * to `declared`.
 */
async function committedEnvelope(
  stored: FabricValue,
  write: (cell: Cell<Record<string, FabricValue>>) => void,
  declared: JSONSchema,
): Promise<{ error: string | undefined; envelope: string }> {
  const storageManager = StorageManager.emulate({ as: signer });
  const runtime = new Runtime({
    apiUrl: new URL("https://example.com"),
    storageManager,
    cfcEnforcementMode: "enforce-explicit",
    cfcWriteFloor: "enforce",
  });
  try {
    const seed = runtime.edit();
    runtime.getCell<FabricValue>(signer.did(), "document", undefined, seed)
      .setRaw(stored);
    expect((await seed.commit().settled).error).toBeUndefined();
    const tx = runtime.edit();
    write(
      runtime.getCell<Record<string, FabricValue>>(
        signer.did(),
        "document",
        declared,
        tx,
      ),
    );
    const { error } = await tx.commit().settled;
    const inspect = runtime.edit();
    try {
      const address = runtime.getCell(signer.did(), "document")
        .getAsNormalizedFullLink();
      return {
        error: error?.message,
        envelope: loadStoredCfcEnvelope(inspect, address).status,
      };
    } finally {
      inspect.abort();
    }
  } finally {
    await runtime.dispose();
    await storageManager.close();
  }
}

/** Ways to write a whole document holding `value` beside a free `title`. */
const wholeWrites: Record<
  string,
  (value: Record<string, FabricValue>) => (writer: Writer) => void
> = {
  "`set()`": (value) => ({ cell }) => cell.set({ title: "t", ...value }),
  "`setRaw()`": (value) => ({ cell }) => cell.setRaw({ title: "t", ...value }),
  "`setRaw()`, then a write of the free field": (value) => ({ cell }) => {
    cell.setRaw(value);
    cell.key("title").set("t");
  },
  "a write of the free field, then `setRaw()`": (value) => ({ cell }) => {
    cell.key("title").set("first");
    cell.setRaw({ title: "t", ...value });
  },
  "a transaction write of the value": (value) => ({ tx, address, declare }) => {
    tx.writeValueOrThrow(address, { title: "t", ...value });
    declare();
  },
  "a transaction write of the document": (value) =>
  (
    { tx, address, declare },
  ) => {
    tx.writeOrThrow({ ...address, path: [] }, {
      value: { title: "t", ...value },
    });
    declare();
  },
  "a transaction write of the document, then a write of the free field":
    (value) => ({ tx, address, declare, cell }) => {
      tx.writeOrThrow({ ...address, path: [] }, { value });
      declare();
      cell.key("title").set("t");
    },
};

/** What a form of `repeatedWrites` writes, and where. */
type Repeated = {
  /** The field the form writes beside the document. */
  field: string;

  /** The document as the transaction finds it, without the field's value. */
  rest: Record<string, FabricValue>;

  /** What the field holds as the transaction finds it. */
  held: FabricValue;

  /** What the field holds once the form has run. */
  left: FabricValue;

  /** A value the field holds in between, which is neither of the two. */
  between: FabricValue;
};

/** `rest` with `value` at `field`, or without the field for `undefined`. */
const withField = (
  rest: Record<string, FabricValue>,
  field: string,
  value: FabricValue,
): Record<string, FabricValue> =>
  value === undefined ? rest : { ...rest, [field]: value };

/**
 * Ways to write a document and one of its fields more than once each in one
 * transaction, which leave the field holding `left`.
 */
const repeatedWrites: Record<
  string,
  (written: Repeated) => (writer: Writer) => void
> = {
  "`setRaw()` of the document and of the field, twice each": (
    { field, rest, held, left, between },
  ) =>
  ({ cell }) => {
    cell.setRaw(withField(rest, field, left));
    cell.key(field).setRaw(between);
    cell.setRaw(withField(rest, field, held));
    cell.key(field).setRaw(left);
  },
  "transaction writes of the value and of the field, twice each": (
    { field, rest, held, left, between },
  ) =>
  ({ tx, address, declare }) => {
    const at = { ...address, path: [field] };
    tx.writeValueOrThrow(address, withField(rest, field, left));
    tx.writeValueOrThrow(at, between);
    tx.writeValueOrThrow(address, withField(rest, field, held));
    tx.writeValueOrThrow(at, left);
    declare();
  },
  "`set()` of the document and of the field, twice each": (
    { field, rest, held, left, between },
  ) =>
  ({ cell }) => {
    cell.set(withField(rest, field, left));
    cell.key(field).set(between);
    cell.set(withField(rest, field, held));
    cell.key(field).set(left);
  },
  "`setRaw()` of the document and `set()` of the field, twice each": (
    { field, rest, held, left, between },
  ) =>
  ({ cell }) => {
    cell.setRaw(withField(rest, field, left));
    cell.key(field).set(between);
    cell.setRaw(withField(rest, field, held));
    cell.key(field).set(left);
  },
  "`update()` of the document and `setRaw()` of the field, twice each": (
    { field, rest, held, left, between },
  ) =>
  ({ cell }) => {
    cell.update({ [field]: left });
    cell.key(field).setRaw(between);
    cell.update({ ...rest, [field]: held });
    cell.key(field).setRaw(left);
  },
  "`setRaw()` of the field, of the document, and of the field": (
    { field, rest, held, left, between },
  ) =>
  ({ cell }) => {
    cell.key(field).setRaw(between);
    cell.setRaw(withField(rest, field, held));
    cell.key(field).setRaw(left);
  },
  "`setRaw()` of the field, then of the document": (
    { field, rest, left, between },
  ) =>
  ({ cell }) => {
    cell.key(field).setRaw(between);
    cell.setRaw(withField(rest, field, left));
  },
};

describe("prepareBoundaryCommit()", () => {
  for (const [kindName, kind] of Object.entries(kinds)) {
    // What a case compares: the reasons as returned and the kind's one
    // refusal, or, for a kind whose refusals name several paths, the reasons
    // with the path left off and the writer refusal alone.
    const written = async (...write: Parameters<typeof refusals>) =>
      kind.severalPaths
        ? withoutPaths(await refusals(...write))
        : await refusals(...write);
    const refused = kind.severalPaths ? [REFUSAL] : [kind.refusal];

    describe(`for ${kindName} under \`writeAuthorizedBy\`, written by a transaction the policy does not name`, () => {
      describe("in a document the transaction creates", () => {
        for (const [name, write] of Object.entries(wholeWrites)) {
          it(`returns the writer refusal for ${name}`, async () => {
            expect(
              await written(
                undefined,
                write({ [kind.field]: kind.holding("forged") }),
              ),
            ).toEqual(refused);
          });
        }

        it("returns nothing for `setRaw()` of a document that leaves the position empty", async () => {
          expect(await written(undefined, wholeWrites["`setRaw()`"]({})))
            .toEqual([]);
        });
      });

      describe("in a stored document whose position is empty", () => {
        for (const [name, write] of Object.entries(wholeWrites)) {
          it(`returns the writer refusal for ${name}`, async () => {
            expect(
              await written(
                { title: "stored" },
                write({ [kind.field]: kind.holding("forged") }),
              ),
            ).toEqual(refused);
          });
        }

        it("returns the writer refusal for `setRaw()` of the field", async () => {
          expect(
            await written(
              { title: "stored" },
              ({ cell }) => cell.key(kind.field).setRaw(kind.holding("forged")),
            ),
          ).toEqual(refused);
        });

        it("returns the writer refusal for `setRaw()` of the field, then a write of the free field", async () => {
          expect(
            await written({ title: "stored" }, ({ cell }) => {
              cell.key(kind.field).setRaw(kind.holding("forged"));
              cell.key("title").set("t");
            }),
          ).toEqual(refused);
        });

        it("returns the writer refusal for `update()` with the field", async () => {
          expect(
            await written(
              { title: "stored" },
              ({ cell }) =>
                cell.update({ [kind.field]: kind.holding("forged") }),
            ),
          ).toEqual(refused);
        });

        it("returns nothing for a write of the free field", async () => {
          expect(
            await written(
              { title: "stored" },
              ({ cell }) => cell.key("title").set("t"),
            ),
          ).toEqual([]);
        });
      });

      describe("written with the document more than once in one transaction", () => {
        const between = kind.holding("between");

        for (const [name, write] of Object.entries(repeatedWrites)) {
          it(`returns the writer refusal for ${name}, that put a value in a document the transaction creates`, async () => {
            expect(
              withoutPaths(
                await refusals(
                  undefined,
                  write({
                    field: kind.field,
                    rest: { title: "t" },
                    held: undefined,
                    left: kind.holding("forged"),
                    between,
                  }),
                ),
              ),
            ).toEqual([REFUSAL]);
          });

          it(`returns the writer refusal for ${name}, that put a value at an empty position`, async () => {
            expect(
              withoutPaths(
                await refusals(
                  { title: "stored", [kind.field]: kind.empty },
                  write({
                    field: kind.field,
                    rest: { title: "stored" },
                    held: kind.empty,
                    left: kind.holding("forged"),
                    between,
                  }),
                ),
              ),
            ).toEqual([REFUSAL]);
          });

          it(`returns the writer refusal for ${name}, that change the value`, async () => {
            expect(
              withoutPaths(
                await refusals(
                  { title: "stored", [kind.field]: kind.holding("kept") },
                  write({
                    field: kind.field,
                    rest: { title: "stored" },
                    held: kind.holding("kept"),
                    left: kind.holding("forged"),
                    between,
                  }),
                ),
              ),
            ).toEqual([REFUSAL]);
          });

          it(`returns the writer refusal for ${name}, that take the value away`, async () => {
            expect(
              withoutPaths(
                await refusals(
                  { title: "stored", [kind.field]: kind.holding("kept") },
                  write({
                    field: kind.field,
                    rest: { title: "stored" },
                    held: kind.holding("kept"),
                    left: kind.empty,
                    between,
                  }),
                ),
              ),
            ).toEqual([REFUSAL]);
          });
        }

        it("returns nothing for `setRaw()` of the free field, twice", async () => {
          expect(
            await refusals(
              { title: "stored", [kind.field]: kind.holding("kept") },
              ({ cell }) => {
                cell.key("title").setRaw("first");
                cell.key("title").setRaw("second");
              },
            ),
          ).toEqual([]);
        });
      });

      describe("in a stored document whose position holds a value", () => {
        const stored = { title: "stored", [kind.field]: kind.holding("kept") };

        for (const [name, write] of Object.entries(wholeWrites)) {
          it(`returns the writer refusal for ${name} that changes the value`, async () => {
            expect(
              await written(
                stored,
                write({ [kind.field]: kind.holding("forged") }),
              ),
            ).toEqual(refused);
          });

          it(`returns the writer refusal for ${name} that leaves the value out`, async () => {
            expect(await written(stored, write({}))).toEqual(refused);
          });
        }

        it("returns the writer refusal for `setRaw()` of the field that empties it", async () => {
          expect(
            await written(
              stored,
              ({ cell }) => cell.key(kind.field).setRaw(kind.empty),
            ),
          ).toEqual(refused);
        });

        it("returns the writer refusal for `setRaw()` of the field that removes it", async () => {
          expect(
            await written(
              stored,
              ({ cell }) => cell.key(kind.field).setRaw(undefined),
            ),
          ).toEqual(refused);
        });

        it("returns the writer refusal for `setRaw()` that removes the document's value", async () => {
          expect(await written(stored, ({ cell }) => cell.setRaw(undefined)))
            .toEqual(refused);
        });

        it("returns the writer refusal for a transaction write that removes the document", async () => {
          expect(
            await written(stored, ({ tx, address, declare }) => {
              tx.writeOrThrow({ ...address, path: [] }, undefined);
              declare();
            }),
          ).toEqual(refused);
        });

        const member = kind.member;
        if (member !== undefined) {
          const memberOf = (cell: Cell<Record<string, FabricValue>>) =>
            member.reduce(
              (held: Cell<FabricValue>, key) =>
                held.key(key) as Cell<FabricValue>,
              cell.key(kind.field) as Cell<FabricValue>,
            );

          it("returns the writer refusal for `setRaw()` of the member that removes it", async () => {
            expect(
              withoutPaths(
                await refusals(
                  stored,
                  ({ cell }) => memberOf(cell).setRaw(undefined),
                ),
              ),
            ).toEqual([REFUSAL]);
          });

          it("returns the writer refusal for `setRaw()` of the member that changes it", async () => {
            expect(
              withoutPaths(
                await refusals(
                  stored,
                  ({ cell }) =>
                    memberOf(cell).setRaw(
                      getValueAtPath(kind.holding("forged"), member),
                    ),
                ),
              ),
            ).toEqual([REFUSAL]);
          });
        }

        it("returns nothing for a write of the free field", async () => {
          expect(
            await written(stored, ({ cell }) => cell.key("title").set("t")),
          ).toEqual([]);
        });
      });
    });
  }

  describe("for members that hold `undefined`, written by a transaction the policy does not name", () => {
    const LIST = [`${REFUSAL}/notes/*`];
    const RECORD = [`${REFUSAL}/byName/*`];
    const stored = { title: "stored", notes: ["kept"], byName: { k: "kept" } };

    /** A list of `length` whose members past the first are holes. */
    const sparse = (length: number): FabricValue[] => {
      const list: FabricValue[] = ["kept"];
      list.length = length;
      return list;
    };

    it("returns the writer refusal for `setRaw()` of a list with one more member", async () => {
      expect(
        await refusals(
          stored,
          ({ cell }) => cell.key("notes").setRaw(["kept", undefined]),
        ),
      ).toEqual(LIST);
    });

    it("returns the writer refusal for `setRaw()` of a list with three more members", async () => {
      expect(
        await refusals(
          stored,
          ({ cell }) =>
            cell.key("notes").setRaw(["kept", undefined, undefined, undefined]),
        ),
      ).toEqual(LIST);
    });

    it("returns the writer refusal for `setRaw()` of a document whose list has one more member", async () => {
      expect(
        await refusals(
          stored,
          ({ cell }) => cell.setRaw({ ...stored, notes: ["kept", undefined] }),
        ),
      ).toEqual(LIST);
    });

    it("returns the writer refusal for `setRaw()` of a longer list whose added members are holes", async () => {
      expect(
        await refusals(
          stored,
          ({ cell }) => cell.key("notes").setRaw(sparse(3)),
        ),
      ).toEqual(LIST);
    });

    it("returns the writer refusal for `setRaw()` of a list of such members where the document held no list", async () => {
      expect(
        await refusals(
          { title: "stored" },
          ({ cell }) => cell.key("notes").setRaw([undefined, undefined]),
        ),
      ).toEqual(LIST);
    });

    it("returns the writer refusal for `set()` of a list with one more member", async () => {
      expect(
        withoutPaths(
          await refusals(
            stored,
            ({ cell }) => cell.key("notes").set(["kept", undefined]),
          ),
        ),
      ).toEqual([REFUSAL]);
    });

    it("returns the writer refusal for `set()` of a document whose list has one more member", async () => {
      expect(
        withoutPaths(
          await refusals(
            stored,
            ({ cell }) => cell.set({ ...stored, notes: ["kept", undefined] }),
          ),
        ),
      ).toEqual([REFUSAL]);
    });

    it("returns the writer refusal for `setRaw()` of a list without a member that held `undefined`", async () => {
      expect(
        await refusals(
          { ...stored, notes: ["kept", undefined] },
          ({ cell }) => cell.key("notes").setRaw(["kept"]),
        ),
      ).toEqual(LIST);
    });

    it("returns nothing for `setRaw()` of a list with the members it had", async () => {
      expect(
        await refusals(
          { ...stored, notes: ["kept", undefined] },
          ({ cell }) => cell.key("notes").setRaw(["kept", undefined]),
        ),
      ).toEqual([]);
    });

    it("returns the writer refusal for `setRaw()` of a record with one more entry", async () => {
      expect(
        await refusals(
          stored,
          ({ cell }) => cell.key("byName").setRaw({ k: "kept", n: undefined }),
        ),
      ).toEqual(RECORD);
    });

    it("returns the writer refusal for `setRaw()` of a document whose record has one more entry", async () => {
      expect(
        await refusals(
          stored,
          ({ cell }) =>
            cell.setRaw({ ...stored, byName: { k: "kept", n: undefined } }),
        ),
      ).toEqual(RECORD);
    });

    it("returns the writer refusal for `set()` of a record with one more entry", async () => {
      expect(
        withoutPaths(
          await refusals(
            stored,
            ({ cell }) => cell.key("byName").set({ k: "kept", n: undefined }),
          ),
        ),
      ).toEqual([REFUSAL]);
    });

    it("returns the writer refusal for `setRaw()` of a list of holes over an empty record", async () => {
      const holes: FabricValue[] = [];
      holes.length = 3;
      expect(
        await refusals(
          { ...stored, byName: {} },
          ({ cell }) => cell.key("byName").setRaw(holes),
        ),
      ).toEqual(RECORD);
    });

    it("returns the writer refusal for `setRaw()` of a record over a list whose other members are holes", async () => {
      expect(
        await refusals(
          { ...stored, notes: sparse(3) },
          ({ cell }) => cell.key("notes").setRaw({ 0: "kept" }),
        ),
      ).toEqual(LIST);
    });

    it("returns the writer refusal for `setRaw()` of a list in a union with one more member of no branch", async () => {
      expect(
        await refusals(
          { title: "stored", list: [1] },
          ({ cell }) => cell.key("list").setRaw([1, undefined]),
          {
            type: "object",
            properties: {
              title: { type: "string" },
              list: {
                type: "array",
                items: { anyOf: [guarded, { type: "number" }] },
              },
            },
          },
        ),
      ).toEqual([`${REFUSAL}/list/*`]);
    });
  });

  describe("for a record whose entries are under `writeAuthorizedBy`, replaced by a list", () => {
    /** Records, and the list written over each, which drops entries. */
    const replaced: Record<
      string,
      { stored: Record<string, FabricValue>; list: FabricValue[] }
    > = {
      "one entry under a negative number": {
        stored: { "-1": "kept" },
        list: [],
      },
      "two entries under negative numbers": {
        stored: { "-1": "kept", "-2": "kept" },
        list: [],
      },
      "an entry under the empty key beside the list's member": {
        stored: { "0": "a", "": "kept" },
        list: ["a"],
      },
      "an entry under `00` beside the list's member": {
        stored: { "0": "a", "00": "kept" },
        list: ["a"],
      },
      "entries under other forms of zero beside the list's member": {
        stored: {
          "0": "a",
          "0.0": "kept",
          "0x0": "kept",
          "0e0": "kept",
          " 0 ": "kept",
        },
        list: ["a"],
      },
      "an entry under a fraction beside the list's member": {
        stored: { "0.5": "kept", "0": "a" },
        list: ["a"],
      },
      "an entry under `-0` beside the list's member": {
        stored: { "-0": "kept", "0": "a" },
        list: ["a"],
      },
      "an entry under `length` that holds the list's length": {
        stored: { "0": "a", length: 1 },
        list: ["a"],
      },
    };

    for (const [name, { stored, list }] of Object.entries(replaced)) {
      it(`returns the writer refusal for \`setRaw()\` of a list over a record with ${name}`, async () => {
        expect(
          await refusals(
            { title: "stored", byName: stored },
            ({ cell }) => cell.key("byName").setRaw(list),
          ),
        ).toEqual([`${REFUSAL}/byName/*`]);
      });
    }

    it("returns nothing for `setRaw()` of a list over a record with the same members at the same indices", async () => {
      expect(
        await refusals(
          { title: "stored", byName: { "0": "a", "1": "b" } },
          ({ cell }) => cell.key("byName").setRaw(["a", "b"]),
        ),
      ).toEqual([]);
    });
  });

  describe("for a field under `writeAuthorizedBy` in one branch of a union", () => {
    const branched = {
      type: "object",
      properties: {
        title: { type: "string" },
        v: { anyOf: [guarded, { type: "number" }] },
        list: {
          type: "array",
          items: { anyOf: [guarded, { type: "number" }] },
        },
      },
    } as const satisfies JSONSchema;

    it("returns the writer refusal for `setRaw()` of the field with a value of that branch", async () => {
      expect(
        await refusals(
          { title: "stored" },
          ({ cell }) => cell.key("v").setRaw("forged"),
          branched,
        ),
      ).toEqual([`${REFUSAL}/v`]);
    });

    it("returns nothing for `setRaw()` of the empty field with a value of the other branch", async () => {
      expect(
        await refusals(
          { title: "stored" },
          ({ cell }) => cell.key("v").setRaw(1),
          branched,
        ),
      ).toEqual([]);
    });

    it("returns the writer refusal for `setRaw()` of the field with a value of the other branch, then of the document with a value of that branch", async () => {
      expect(
        await refusals({ title: "stored" }, ({ cell }) => {
          cell.key("v").setRaw(1);
          cell.setRaw({ title: "stored", v: "forged" });
        }, branched),
      ).toEqual([`${REFUSAL}/v`]);
    });

    it("returns the writer refusal for `setRaw()` of the field that replaces a value of that branch with one of the other", async () => {
      expect(
        await refusals(
          { title: "stored", v: "kept" },
          ({ cell }) => cell.key("v").setRaw(1),
          branched,
        ),
      ).toEqual([`${REFUSAL}/v`]);
    });

    it("returns the writer refusal for `setRaw()` of the document that replaces a value of that branch with one of the other", async () => {
      expect(
        await refusals(
          { title: "stored", v: "kept" },
          ({ cell }) => cell.setRaw({ title: "stored", v: 1 }),
          branched,
        ),
      ).toEqual([`${REFUSAL}/v`]);
    });

    it("returns the writer refusal for `setRaw()` of a list that replaces a member of that branch with one of the other", async () => {
      expect(
        await refusals(
          { title: "stored", list: ["kept"] },
          ({ cell }) => cell.key("list").setRaw([1]),
          branched,
        ),
      ).toEqual([`${REFUSAL}/list/*`]);
    });

    it("returns the writer refusal for `setRaw()` of a member that replaces a value of that branch with one of the other", async () => {
      expect(
        withoutPaths(
          await refusals(
            { title: "stored", list: ["kept"] },
            ({ cell }) =>
              (cell.key("list") as Cell<FabricValue[]>).key(0).setRaw(1),
            branched,
          ),
        ),
      ).toEqual([REFUSAL]);
    });

    it("returns nothing for `setRaw()` of a list that replaces a member of the other branch with another of it", async () => {
      expect(
        await refusals(
          { title: "stored", list: [1] },
          ({ cell }) => cell.key("list").setRaw([2]),
          branched,
        ),
      ).toEqual([]);
    });
  });

  describe("for a field under `writeAuthorizedBy` with a default", () => {
    const defaulted = {
      type: "object",
      properties: {
        title: { type: "string" },
        note: { ...guarded, default: "d" },
      },
    } as const satisfies JSONSchema;

    it("returns the writer refusal for `setRaw()` of the document, of the field with the default, and of the document with another value", async () => {
      expect(
        await refusals({ title: "stored" }, ({ cell }) => {
          cell.setRaw({ title: "second" });
          cell.key("note").setRaw("d");
          cell.setRaw({ title: "second", note: "forged" });
        }, defaulted),
      ).toEqual([`${REFUSAL}/note`]);
    });
  });

  describe("for a field that claims to be an exact copy of another", () => {
    const copying = {
      type: "object",
      properties: {
        title: { type: "string" },
        entered: { type: "string" },
        confirmed: { type: "string", ifc: { exactCopyOf: ["entered"] } },
      },
    } as const satisfies JSONSchema;

    for (const [name, write] of Object.entries(wholeWrites)) {
      it(`returns the claim's refusal for ${name} whose fields differ`, async () => {
        expect(
          await refusals(
            undefined,
            write({ entered: "a", confirmed: "b" }),
            copying,
          ),
        ).toEqual(["cfc-verdict: exactCopyOf failed at /confirmed"]);
      });

      it(`returns nothing for ${name} whose fields agree`, async () => {
        expect(
          await refusals(
            undefined,
            write({ entered: "a", confirmed: "a" }),
            copying,
          ),
        ).toEqual([]);
      });
    }

    it("returns the claim's refusal for `setRaw()` of the source field, then of a document whose fields differ", async () => {
      expect(
        await refusals({ title: "stored" }, ({ cell }) => {
          cell.key("entered").setRaw("b");
          cell.setRaw({ title: "t", entered: "a", confirmed: "b" });
        }, copying),
      ).toEqual(["cfc-verdict: exactCopyOf failed at /confirmed"]);
    });

    it("returns the claim's refusal for `setRaw()` of the claiming field, then of a document whose fields differ", async () => {
      expect(
        await refusals({ title: "stored" }, ({ cell }) => {
          cell.key("confirmed").setRaw("a");
          cell.setRaw({ title: "t", entered: "a", confirmed: "b" });
        }, copying),
      ).toEqual(["cfc-verdict: exactCopyOf failed at /confirmed"]);
    });

    it("returns nothing for `setRaw()` of the source field, then of a document whose fields agree", async () => {
      expect(
        await refusals({ title: "stored" }, ({ cell }) => {
          cell.key("entered").setRaw("b");
          cell.setRaw({ title: "t", entered: "a", confirmed: "a" });
        }, copying),
      ).toEqual([]);
    });
  });

  describe("for a field with a required-integrity floor, in a document the transaction creates", () => {
    const floored = {
      type: "object",
      properties: {
        title: { type: "string" },
        out: { type: "string", ifc: { requiredIntegrity: ["admin"] } },
      },
    } as const satisfies JSONSchema;

    const FLOOR =
      "cfc-verdict: write floor failed at /out (requiredIntegrity, §8.12.4.1)";

    for (const [name, write] of Object.entries(wholeWrites)) {
      it(`returns the floor's refusal for ${name} of a value nothing endorses`, async () => {
        expect(await refusals(undefined, write({ out: "plain" }), floored))
          .toEqual([FLOOR]);
      });
    }

    it("returns the floor's refusal for `set()` of the field alone", async () => {
      expect(
        await refusals(
          undefined,
          ({ cell }) => cell.key("out").set("plain"),
          floored,
        ),
      ).toEqual([FLOOR]);
    });

    it("returns nothing for `setRaw()` of a document that leaves the field out", async () => {
      expect(await refusals(undefined, wholeWrites["`setRaw()`"]({}), floored))
        .toEqual([]);
    });

    it("returns the floor's refusal for `setRaw()` of the field that puts a value there and takes it away, then of the document", async () => {
      expect(
        await refusals({ title: "stored" }, ({ cell }) => {
          cell.key("out").setRaw("between");
          cell.key("out").setRaw(undefined);
          cell.setRaw({ title: "stored", out: "plain" });
        }, floored),
      ).toEqual([FLOOR]);
    });
  });

  describe("for a transaction that offers no write details", () => {
    /** `tx` without the two methods that return its write details. */
    const withoutDetails = (tx: IExtendedStorageTransaction) =>
      new Proxy(tx, {
        get(target, property) {
          if (
            property === "getWriteDetails" ||
            property === "getWriteDetailsForTarget"
          ) {
            return undefined;
          }
          const member = Reflect.get(target, property, target);
          return typeof member === "function" ? member.bind(target) : member;
        },
      });

    for (const [kindName, kind] of Object.entries(kinds)) {
      it(`returns the writer refusal for \`setRaw()\` of a document that changes ${kindName}`, async () => {
        expect(
          withoutPaths(
            await refusals(
              { title: "stored", [kind.field]: kind.holding("kept") },
              ({ cell }) =>
                cell.setRaw({
                  title: "stored",
                  [kind.field]: kind.holding("forged"),
                }),
              schema,
              withoutDetails,
            ),
          ),
        ).toEqual([REFUSAL]);
      });
    }

    it("returns nothing for `setRaw()` of the free field", async () => {
      expect(
        await refusals(
          { title: "stored", notes: ["kept"] },
          ({ cell }) => cell.key("title").setRaw("t"),
          schema,
          withoutDetails,
        ),
      ).toEqual([]);
    });
  });

  describe("for a stored list whose members are under `writeAuthorizedBy`", () => {
    it("returns the writer refusal for `push()` by a transaction the policy does not name", async () => {
      expect(
        await refusals(
          { title: "stored", notes: [] },
          ({ cell }) => (cell.key("notes") as Cell<string[]>).push("forged"),
        ),
      ).toEqual([kinds["a member of a list"].refusal]);
    });
  });

  describe("for a stored position that holds a value, restated by a transaction the policy does not name", () => {
    // A writer that attempts a write at an address attempts every position
    // beneath it that holds a value, whether or not it leaves the position as
    // it found it. A raw write (`setRaw()`) is held only where it changes
    // what a list member or record entry holds, and is not attempted at all
    // where it writes the value an address already holds. A field and a field
    // of a nested record are under no `*`, and their cases check that the
    // rule for a concrete path is as it was.

    for (const [kindName, kind] of Object.entries(kinds)) {
      describe(`for ${kindName}`, () => {
        const stored = { title: "stored", [kind.field]: kind.holding("kept") };
        const restated = { title: "t", [kind.field]: kind.holding("kept") };
        // A write through the cell restates the stored value it read back
        // raw, so that each record of a list stays the one stored, in place,
        // rather than being stored again as a document of its own. (A value
        // read back with `get()` would be the cell's own, whose write to
        // itself writes nothing.)
        const raw = (cell: Cell<Record<string, FabricValue>>) =>
          cell.getRaw() as Record<string, FabricValue>;
        const held = (cell: Cell<Record<string, FabricValue>>) =>
          raw(cell)[kind.field];
        const expectRefused = (reasons: string[]) =>
          expect(reasons).toEqual([kind.refusal]);

        it("returns the writer refusal for `set()` of the document that changes the free field", async () => {
          expectRefused(
            await refusals(
              stored,
              ({ cell }) => cell.set({ ...raw(cell), title: "t" }),
            ),
          );
        });

        it("returns the writer refusal for `update()` that changes the free field", async () => {
          expectRefused(
            await refusals(
              stored,
              ({ cell }) =>
                cell.update({ title: "t", [kind.field]: held(cell) }),
            ),
          );
        });

        it("returns the writer refusal for `set()` of the field with the value it holds", async () => {
          expectRefused(
            await refusals(
              stored,
              ({ cell }) => cell.key(kind.field).set(held(cell)),
            ),
          );
        });

        it("returns the writer refusal for `applyCfcSchemaToExistingValue()`", async () => {
          expectRefused(
            await refusals(
              stored,
              ({ cell }) => cell.applyCfcSchemaToExistingValue(),
            ),
          );
        });

        it(
          kind.member === undefined
            ? "returns the writer refusal for `setRaw()` of the document that changes the free field"
            : "returns nothing for `setRaw()` of the document that changes the free field",
          async () => {
            const reasons = await refusals(
              stored,
              ({ cell }) => cell.setRaw(restated),
            );
            if (kind.member === undefined) expectRefused(reasons);
            else expect(reasons).toEqual([]);
          },
        );

        it("returns nothing for `setRaw()` of the field with the value it holds", async () => {
          expect(
            await refusals(
              stored,
              ({ cell }) => cell.key(kind.field).setRaw(kind.holding("kept")),
            ),
          ).toEqual([]);
        });
      });
    }

    it("returns the writer refusal for `set()` of a record that restates an entry holding `undefined`", async () => {
      expect(
        await refusals(
          { title: "stored", byName: { k: undefined } },
          ({ cell }) => cell.key("byName").set({ k: undefined }),
        ),
      ).toEqual([kinds["an entry of a record"].refusal]);
    });

    it("returns the writer refusal for `set()` of a list that restates a member holding `undefined`", async () => {
      expect(
        await refusals(
          { title: "stored", notes: [undefined] },
          ({ cell }) => cell.key("notes").set([undefined]),
        ),
      ).toEqual([kinds["a member of a list"].refusal]);
    });

    it("returns the writer refusal for `set()` of an entry whose own key is `*`, with the value it holds", async () => {
      expect(
        await refusals(
          { title: "stored", byName: { "*": "kept" } },
          ({ cell }) => cell.key("byName").key("*").set("kept"),
        ),
      ).toEqual([kinds["an entry of a record"].refusal]);
    });

    it("returns the writer refusal for `set()` of the document that restates a member of a list of lists", async () => {
      expect(
        await refusals(
          { title: "stored", groups: [["kept"]] },
          ({ cell }) => cell.set({ title: "t", groups: [["kept"]] }),
          {
            type: "object",
            properties: {
              title: { type: "string" },
              groups: {
                type: "array",
                items: { type: "array", items: guarded },
              },
            },
          },
        ),
      ).toEqual([`${REFUSAL}/groups/*/*`]);
    });

    it("returns nothing for `set()` of the document that restates an empty list and an empty record", async () => {
      expect(
        await refusals(
          { title: "stored", notes: [], byName: {} },
          ({ cell }) => cell.set({ title: "t", notes: [], byName: {} }),
        ),
      ).toEqual([]);
    });

    it("returns nothing for `set()` of the document that restates a list of holes", async () => {
      expect(
        await refusals(
          { title: "stored", notes: new Array(2) },
          ({ cell }) => cell.set({ title: "t", notes: new Array(2) }),
        ),
      ).toEqual([]);
    });
  });

  describe("for a stored list whose members are under `writeAuthorizedBy`, restated by the writer the policy names", () => {
    it("leaves the commit's reads of the document as the writer's own", async () => {
      // The decision reads the values the writer attempted, where the writer
      // read them, so the commit conflicts with no write the writer's reads
      // would not conflict with.

      let rootReads: string[] = [];
      expect(
        await refusals(
          { title: "stored", notes: ["kept"] },
          ({ tx, cell }) => {
            setCfcTrustSnapshot(tx, {
              id: `trust-${signer.did()}`,
              actingPrincipal: signer.did(),
            });
            setCfcImplementationIdentity(tx, {
              kind: "builtin",
              builtinId: "trusted",
            });
            cell.key("notes").set(["kept"]);
          },
          schema,
          (tx) => tx,
          (tx, address) => {
            rootReads = commitReadActivities(
              address.space,
              (tx as unknown as {
                tx: Parameters<typeof commitReadActivities>[1];
              })
                .tx,
              getTransactionReadActivities(tx),
            ).filter((read) =>
              read.id === address.id && read.path.length === 1 &&
              read.nonRecursive !== true
            ).map((read) => read.path.join("/"));
          },
        ),
      ).toEqual([]);
      expect(rootReads).toEqual([]);
    });
  });

  describe("for a stored list whose members are under `writeAuthorizedBy` in one branch of a union", () => {
    // An append attempts the members it adds and no member the list already
    // holds. The appends of the other branch's members guard that: they are
    // refused only where the append's read of the list attempts the list.

    const branched = {
      type: "object",
      properties: {
        title: { type: "string" },
        list: {
          type: "array",
          items: { anyOf: [guarded, { type: "number" }] },
        },
      },
    } as const satisfies JSONSchema;
    const list = (cell: Cell<Record<string, FabricValue>>) =>
      cell.key("list") as Cell<(string | number)[]>;

    it("returns nothing for `push()` of a member of the other branch", async () => {
      expect(
        await refusals(
          { title: "stored", list: ["kept"] },
          ({ cell }) => list(cell).push(1),
          branched,
        ),
      ).toEqual([]);
    });

    it("returns nothing for `pushAll()` of members of the other branch", async () => {
      expect(
        await refusals(
          { title: "stored", list: ["kept"] },
          ({ cell }) => list(cell).pushAll([1, 2]),
          branched,
        ),
      ).toEqual([]);
    });

    it("returns nothing for `addUnique()` of a member of the other branch", async () => {
      expect(
        await refusals(
          { title: "stored", list: ["kept"] },
          ({ cell }) => list(cell).addUnique(1),
          branched,
        ),
      ).toEqual([]);
    });

    it("returns the writer refusal for `push()` of a member of that branch", async () => {
      expect(
        await refusals(
          { title: "stored", list: ["kept"] },
          ({ cell }) => list(cell).push("forged"),
          branched,
        ),
      ).toEqual([`${REFUSAL}/list/*`]);
    });

    it("returns the writer refusal for `set()` of the list with a member of the other branch added", async () => {
      expect(
        await refusals(
          { title: "stored", list: ["kept"] },
          ({ cell }) => cell.key("list").set(["kept", 1]),
          branched,
        ),
      ).toEqual([`${REFUSAL}/list/*`]);
    });
  });

  describe("for a stored list whose first position is under `writeAuthorizedBy`", () => {
    it("returns nothing for `push()` of a member after it", async () => {
      // A push attempts the position it adds, and not the claimed one.

      expect(
        await refusals(
          { title: "stored", tuple: ["kept"] },
          ({ cell }) => (cell.key("tuple") as Cell<string[]>).push("more"),
          {
            type: "object",
            properties: {
              title: { type: "string" },
              tuple: {
                type: "array",
                prefixItems: [guarded],
                items: { type: "string" },
              },
            },
          },
        ),
      ).toEqual([]);
    });
  });

  describe("for a document stored without an envelope, appended to with no member", () => {
    // An append that adds nothing writes nothing and attempts nothing, so it
    // records no policy for the list: a document stored without an envelope
    // keeps none, as it does after a write of another field.

    const claims = {
      "the list": {
        type: "object",
        properties: {
          title: { type: "string" },
          notes: {
            type: "array",
            items: { type: "string" },
            ifc: { writeAuthorizedBy: ["trusted"] },
          },
        },
      },
      "its members": schema,
    } as const satisfies Record<string, JSONSchema>;

    for (const [claimed, declared] of Object.entries(claims)) {
      describe(`under a claim on ${claimed}`, () => {
        it("commits `pushAll()` of no members and stores no envelope", async () => {
          expect(
            await committedEnvelope(
              { title: "stored", notes: ["kept"] },
              (cell) => (cell.key("notes") as Cell<string[]>).pushAll([]),
              declared,
            ),
          ).toEqual({ error: undefined, envelope: "none" });
        });

        it("commits `addUnique()` of a member the list holds and stores no envelope", async () => {
          expect(
            await committedEnvelope(
              { title: "stored", notes: ["kept"] },
              (cell) => (cell.key("notes") as Cell<string[]>).addUnique("kept"),
              declared,
            ),
          ).toEqual({ error: undefined, envelope: "none" });
        });
      });
    }
  });
});
