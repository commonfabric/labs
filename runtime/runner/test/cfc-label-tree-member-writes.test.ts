// A persist over a stored version-3 envelope changes the label map in place:
// it writes the rows that differ and leaves every other row as the store
// holds it. These tests cover which members such a persist writes, when it
// writes the envelope whole to drop the labels no row names any longer, and
// what the store holds when two sessions change one document's map at once.
//
// The sessions are two `Runtime`s on one in-process server whose fan-out is
// manual (the harness of `cfc-asserted-root-concurrency.test.ts`), so nothing
// one session commits reaches the other until the test says so. What the
// store holds is read through a further session that connects afterwards.

import { expect } from "@std/expect";
import { cfcAtom } from "@commonfabric/api/cfc";
import { maxOf } from "@commonfabric/collections/math";
import { Identity } from "@commonfabric/identity";
import { labelTreeEntries } from "@commonfabric/memory/v2/cfc-label-tree";
import * as MemoryV2Server from "@commonfabric/memory/v2/server";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import { clock } from "@commonfabric/test-support/fake-clock";

import type { JSONSchema } from "../src/builder/types.ts";
import type { Cell } from "../src/cell.ts";
import {
  readStoredCfcMetadata,
  readStoredTreeEnvelope,
} from "../src/cfc/metadata.ts";
import type { LabelMapEntry, StoredCfcMetadata } from "../src/cfc/types.ts";
import type { IExtendedStorageTransaction } from "../src/storage/interface.ts";
import { getTransactionWriteAttempts } from "../src/storage/transaction-inspection.ts";
import { EmulatedStorageManager } from "../src/storage/v2-emulate.ts";
import { Runtime } from "../src/runtime.ts";
import { newSharedServer } from "./memory-v2-test-utils.ts";

const signer = await Identity.fromPassphrase("cfc-label-tree-member-writes");
const space = signer.did();

const SECRET = cfcAtom.space(space);

/** A note whose content is confidential to the space. */
const NOTE_SCHEMA = {
  type: "object",
  ifc: { confidentiality: [SECRET] },
} as unknown as JSONSchema;

/**
 * The note numbered `index`, whose content is confidential to the space or
 * to a resource no other note names, so that what is derived from it has a
 * label of its own and may still be written in the space.
 */
const numberedNoteSchema = (index: number): JSONSchema =>
  ({
    type: "object",
    ifc: {
      confidentiality: [
        { anyOf: [SECRET, cfcAtom.resource("note", `${index}`)] },
      ],
    },
  }) as unknown as JSONSchema;

/**
 * How many labels that no row names a persist leaves in a label map: past
 * this many, and past the labels in use, it writes the envelope whole.
 */
const UNUSED_LABELS = 16;

/** The shared document, whose members declare no policy of their own. */
const SHARED_SCHEMA = {
  type: "object",
  properties: {
    a: { type: "string" },
    b: { type: "string" },
    c: { type: "string" },
    d: {
      type: "object",
      properties: { x: { type: "string" }, y: { type: "string" } },
    },
    m: { type: "object", additionalProperties: { type: "string" } },
  },
} as unknown as JSONSchema;

type Shared = {
  a: string;
  b: string;
  c: string;
  d: { x: string; y: string };
  m: Record<string, string>;
};
type Member = "a" | "b" | "c";
type Session = { storage: EmulatedStorageManager; runtime: Runtime };

/**
 * Forty paths beneath the member `m`. Labeling all of them takes more
 * characters by member than the floor a persist writes `rows` whole above,
 * and more than the whole of the rows the tree then holds.
 */
const MANY: readonly (readonly string[])[] = Array.from(
  { length: 40 },
  (_, index) => ["m", `n${index}`],
);

/** What `m` holds once the note is written to each of {@link MANY}. */
const MANY_WRITTEN = Object.fromEntries(MANY.map(([, name]) => [name, "s"]));

describe("CFC label tree member writes", () => {
  let server: MemoryV2Server.Server;
  const sessions: Session[] = [];

  /**
   * Opens a session against the shared server, one that writes version-3
   * envelopes unless `labelTable` is `false`.
   */
  const connect = (labelTable = true): Session => {
    const storage = EmulatedStorageManager.connectTo(server, { as: signer });
    const runtime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: storage,
      cfcFlowLabels: "persist",
      cfcContentAddressedLabels: true,
      experimental: { cfcLabelTableEnvelopes: labelTable },
    });
    const session = { storage, runtime };
    sessions.push(session);
    return session;
  };

  beforeEach(() => {
    server = newSharedServer({ subscriptionRefreshDelayMs: "manual" });
  });

  afterEach(async () => {
    for (const session of sessions.splice(0).reverse()) {
      await session.runtime.dispose();
      await session.storage.close();
    }
    await server.close();
  });

  /**
   * Prepares `tx` for its commit, and returns the paths it writes at or
   * beneath the `["cfc"]` member of the shared document, each joined by `/`.
   */
  const prepare = (
    session: Session,
    tx: IExtendedStorageTransaction,
  ): string[] => {
    session.runtime.prepareTxForCommit(tx);
    const id = session.runtime.getCell(space, "shared")
      .getAsNormalizedFullLink().id;
    return [...getTransactionWriteAttempts(tx) ?? []]
      .filter((write) => write.id === id && write.path[0] === "cfc")
      .map((write) => write.path.join("/"));
  };

  /** Commits `tx`, and returns the error the store answered with, if any. */
  const commit = async (
    session: Session,
    tx: IExtendedStorageTransaction,
  ): Promise<{ name?: string } | undefined> => {
    session.runtime.prepareTxForCommit(tx);
    return (await tx.commit({ holdSyncedUntilCovered: false }).verdict)
      .error as { name?: string } | undefined;
  };

  /** Delivers every commit to every session. */
  const deliver = async (): Promise<void> => {
    await server.flushSessions([space]);
    await clock.settle();
    for (const session of sessions) {
      await session.runtime.storageManager.synced();
    }
  };

  /**
   * A transaction of `session` that writes what it reads of the note to the
   * member `member` of the shared document, so that the member's label is
   * derived from the note's.
   */
  const copyNoteTo = (
    session: Session,
    member: Member,
  ): IExtendedStorageTransaction => {
    const tx = session.runtime.edit();
    const shared = session.runtime.getCell<Shared>(
      space,
      "shared",
      SHARED_SCHEMA,
      tx,
    );
    const note = session.runtime
      .getCell<{ text: string }>(space, "note", NOTE_SCHEMA, tx).get();
    shared.key(member).set(`${note.text} for ${member}`);
    return tx;
  };

  /**
   * A transaction of `session` that writes what it reads of the note to the
   * member `member` of the shared document through a schema that declares
   * that member confidential to the space, which the stored schema does
   * not, so that the persist changes the schema the envelope names.
   */
  const copyNoteThroughDeclaringSchemaTo = (
    session: Session,
    member: Member,
  ): IExtendedStorageTransaction => {
    const tx = session.runtime.edit();
    const other = {
      ...SHARED_SCHEMA as Record<string, unknown>,
      properties: {
        ...(SHARED_SCHEMA as { properties: Record<string, unknown> })
          .properties,
        [member]: { type: "string", ifc: { confidentiality: [SECRET] } },
      },
    } as unknown as JSONSchema;
    const shared = session.runtime.getCell<Shared>(space, "shared", other, tx);
    const note = session.runtime
      .getCell<{ text: string }>(space, "note", NOTE_SCHEMA, tx).get();
    shared.key(member).set(`${note.text} for ${member}`);
    return tx;
  };

  /**
   * A transaction of `session` that writes what it reads of the note
   * numbered `index` to the path `path` of the shared document without
   * reading what that path holds, so that the path's label is derived from
   * that note's alone and is the label of no other path.
   */
  const writeNumberedNoteUnreadTo = (
    session: Session,
    index: number,
    path: readonly string[],
  ): IExtendedStorageTransaction => {
    const tx = session.runtime.edit();
    const { text } = session.runtime.getCell<{ text: string }>(
      space,
      `note-${index}`,
      numberedNoteSchema(index),
      tx,
    ).get();
    const shared = session.runtime
      .getCell(space, "shared", SHARED_SCHEMA, tx).getAsNormalizedFullLink();
    tx.writeValueOrThrow({ ...shared, path: [...path] }, text);
    return tx;
  };

  /**
   * A transaction of `session` that writes the literal `text` to the member
   * `member` of the shared document without reading that member, so that
   * the commit carries no read of the value it replaces.
   */
  const writeUnreadLiteralTo = (
    session: Session,
    member: Member,
    text: string,
  ): IExtendedStorageTransaction => {
    const tx = session.runtime.edit();
    const shared = session.runtime
      .getCell(space, "shared", SHARED_SCHEMA, tx).getAsNormalizedFullLink();
    tx.writeValueOrThrow({ ...shared, path: [member] }, text);
    return tx;
  };

  /**
   * A transaction of `session` that writes what it reads of the note to the
   * path `path` of the shared document without reading what that path
   * holds: to both members of `d` where `path` is `["d"]`, and to `d.x`
   * otherwise.
   */
  const writeNoteUnreadTo = (
    session: Session,
    path: readonly ["d"] | readonly ["d", "x"],
  ): IExtendedStorageTransaction => {
    const tx = session.runtime.edit();
    const { text } = session.runtime
      .getCell<{ text: string }>(space, "note", NOTE_SCHEMA, tx).get();
    const shared = session.runtime
      .getCell(space, "shared", SHARED_SCHEMA, tx).getAsNormalizedFullLink();
    tx.writeValueOrThrow(
      { ...shared, path: [...path] },
      path.length === 1 ? { x: `${text} whole`, y: `${text} whole` } : text,
    );
    return tx;
  };

  /**
   * A transaction of `session` that writes what it reads of the note to each
   * of `paths` of the shared document without reading what any of them
   * holds, so that the commit carries no read of a value it replaces.
   */
  const writeNoteUnreadToEach = (
    session: Session,
    paths: readonly (readonly string[])[],
  ): IExtendedStorageTransaction => {
    const tx = session.runtime.edit();
    const { text } = session.runtime
      .getCell<{ text: string }>(space, "note", NOTE_SCHEMA, tx).get();
    const shared = session.runtime
      .getCell(space, "shared", SHARED_SCHEMA, tx).getAsNormalizedFullLink();
    for (const path of paths) {
      tx.writeValueOrThrow({ ...shared, path: [...path] }, text);
    }
    return tx;
  };

  /** A transaction of `session` that writes a literal to `member`. */
  const writeLiteralTo = (
    session: Session,
    member: Member,
  ): IExtendedStorageTransaction => {
    const tx = session.runtime.edit();
    (session.runtime.getCell(space, "shared", SHARED_SCHEMA, tx) as Cell<
      Shared
    >).key(member).set("plain");
    return tx;
  };

  /**
   * Seeds the note and the shared document through `session`, writes each of
   * `members` from the note so that the document stores a label map with
   * rows for them, and loads both documents in every other session.
   */
  const seed = async (
    session: Session,
    members: readonly Member[] = ["c"],
  ): Promise<void> => {
    const tx = session.runtime.edit();
    session.runtime.getCell(space, "note", NOTE_SCHEMA, tx).set({ text: "s" });
    session.runtime.getCell(space, "shared", SHARED_SCHEMA, tx).set({
      a: "one",
      b: "one",
      c: "one",
      d: { x: "one", y: "one" },
      m: {},
    });
    expect(await commit(session, tx)).toBeUndefined();
    for (const member of members) {
      expect(await commit(session, copyNoteTo(session, member)))
        .toBeUndefined();
    }
    await deliver();
    for (const peer of sessions) {
      for (const cause of ["note", "shared"]) {
        const cell = peer.runtime.getCell(space, cause);
        await cell.sync();
        await cell.pull();
      }
    }
  };

  /**
   * Seeds `count` numbered notes through `session`, and loads them in every
   * other session.
   */
  const seedNumberedNotes = async (
    session: Session,
    count: number,
  ): Promise<void> => {
    const tx = session.runtime.edit();
    for (let index = 0; index < count; index++) {
      session.runtime
        .getCell(space, `note-${index}`, numberedNoteSchema(index), tx)
        .set({ text: `s${index}` });
    }
    expect(await commit(session, tx)).toBeUndefined();
    await deliver();
    for (const peer of sessions) {
      for (let index = 0; index < count; index++) {
        const cell = peer.runtime.getCell(space, `note-${index}`);
        await cell.sync();
        await cell.pull();
      }
    }
  };

  /**
   * How many labels the shared document's label map holds as `session` has
   * it, and how many of them a row names.
   */
  const labelTable = (session: Session): { held: number; used: number } => {
    const tx = session.runtime.edit();
    const envelope = readStoredTreeEnvelope(
      tx,
      session.runtime.getCell(space, "shared").getAsNormalizedFullLink(),
      undefined,
    );
    tx.abort();
    if (envelope === undefined) return { held: 0, used: 0 };
    const names = Object.keys(envelope.labelMap.labels);
    // Each entry's label is its name here, so the entries name the labels
    // in use.
    const entries = labelTreeEntries(
      envelope.labelMap,
      Object.fromEntries(names.map((name) => [name, name])),
    );
    return {
      held: names.length,
      used: new Set(entries.map((entry) => entry.label)).size,
    };
  };

  /**
   * How many labels the shared document's label map holds, as `session` has
   * it, that no row names.
   */
  const unusedLabels = (session: Session): number => {
    const { held, used } = labelTable(session);
    return held - used;
  };

  /**
   * Writes the numbered notes to the member `a` through `session`, one
   * after another from the first, until the label map holds
   * {@link UNUSED_LABELS} labels that no row names: each write gives `a`
   * the label of its note, and leaves the labels of the write before it
   * with no row that names them. Returns the number of the next note.
   */
  const leaveUnusedLabels = async (session: Session): Promise<number> => {
    let index = 0;
    for (; unusedLabels(session) < UNUSED_LABELS; index++) {
      const tx = writeNumberedNoteUnreadTo(session, index, ["a"]);
      expect(prepare(session, tx)).not.toContain("cfc");
      expect(await commit(session, tx)).toBeUndefined();
    }
    expect(unusedLabels(session)).toBe(UNUSED_LABELS);
    return index;
  };

  /** What the store holds of the shared document, read by a new session. */
  const stored = async (): Promise<{
    value: unknown;
    version: StoredCfcMetadata["version"] | undefined;
    entries: readonly LabelMapEntry[];
  }> => {
    await deliver();
    const { runtime } = connect();
    const cell = runtime.getCell<Shared>(space, "shared", SHARED_SCHEMA);
    await cell.sync();
    await cell.pull();
    const tx = runtime.edit();
    const metadata = readStoredCfcMetadata(tx, cell.getAsNormalizedFullLink());
    tx.abort();
    return {
      value: cell.getRaw(),
      version: metadata?.version,
      entries: metadata?.labelMap.entries ?? [],
    };
  };

  /**
   * The derived entries of the shared document, each as its path and what
   * it observes, in order.
   */
  const derivedRows = (entries: readonly LabelMapEntry[]): string[] =>
    entries
      .filter((entry) => entry.origin === "derived")
      .map((entry) => `${entry.path.join("/")} ${entry.observes}`)
      .sort();

  describe("a persist over a stored version-3 envelope", () => {
    it("writes the rows of the member it labels, and no other member of the envelope", async () => {
      const session = connect();
      await seed(session);

      const writes = prepare(session, copyNoteTo(session, "a"));

      expect(writes.length).toBeGreaterThan(0);
      for (const path of writes) {
        expect(path).toMatch(/^cfc\/labelMap\/rows\/\.a\//);
      }
    });

    it("leaves the rows of the other members in the tree the store holds", async () => {
      const session = connect();
      await seed(session);

      expect(await commit(session, copyNoteTo(session, "a"))).toBeUndefined();

      const { version, entries } = await stored();
      expect(version).toBe(3);
      expect(derivedRows(entries)).toEqual([
        "a shape",
        "a value",
        "c shape",
        "c value",
      ]);
    });

    it("removes the row a write of a literal drops, and leaves the member's other row", async () => {
      const session = connect();
      await seed(session);

      const tx = writeLiteralTo(session, "c");
      const writes = prepare(session, tx);
      expect(await commit(session, tx)).toBeUndefined();

      // `k25` is the member name of a derived row that observes a value.
      expect(writes.filter((path) => path.startsWith("cfc/labelMap/")))
        .toEqual(["cfc/labelMap/rows/.c/k25"]);
      expect(derivedRows((await stored()).entries)).toEqual(["c shape"]);
    });

    it("writes `rows` whole where its rows written by member would take more characters than the floor and than the whole of `rows`", async () => {
      const session = connect();
      await seed(session);

      const tx = writeNoteUnreadToEach(session, MANY);
      const writes = prepare(session, tx);
      expect(await commit(session, tx)).toBeUndefined();

      expect(writes).toEqual(["cfc/labelMap/rows"]);
      const rows = derivedRows((await stored()).entries);
      expect(rows.length).toBe(2 * MANY.length + 2);
      expect(rows).toContain("c value");
      expect(rows).toContain("m/n39 value");
    });

    it("writes the envelope whole where its member writes would leave more labels that no row names than the bound and than the labels in use", async () => {
      const session = connect();
      await seed(session);
      await seedNumberedNotes(session, 2 * UNUSED_LABELS);
      const next = await leaveUnusedLabels(session);
      const { used } = labelTable(session);
      expect(used).toBeLessThan(UNUSED_LABELS);

      const tx = writeNumberedNoteUnreadTo(session, next, ["a"]);
      const writes = prepare(session, tx);
      expect(await commit(session, tx)).toBeUndefined();

      expect(writes).toEqual(["cfc"]);
      expect(labelTable(session)).toEqual({ held: used, used });
      const { value, version, entries } = await stored();
      expect((value as Shared).a).toBe(`s${next}`);
      expect(version).toBe(3);
      expect(derivedRows(entries)).toEqual([
        "a shape",
        "a value",
        "c shape",
        "c value",
      ]);
    });

    it("writes by member where the labels no row names are more than the bound and no more than the labels in use", async () => {
      const session = connect();
      await seed(session);
      await seedNumberedNotes(session, 3 * UNUSED_LABELS);
      // A label of its own for each of these members of `m`, so that the
      // map uses more labels than the bound.
      let index = 0;
      for (; index <= UNUSED_LABELS; index++) {
        const tx = writeNumberedNoteUnreadTo(session, index, [
          "m",
          `n${index}`,
        ]);
        expect(await commit(session, tx)).toBeUndefined();
      }
      expect(labelTable(session).used).toBeGreaterThan(UNUSED_LABELS);

      // Each write of `a` leaves the labels of the write before it with no
      // row that names them.
      for (; unusedLabels(session) <= UNUSED_LABELS; index++) {
        const tx = writeNumberedNoteUnreadTo(session, index, ["a"]);
        expect(prepare(session, tx)).not.toContain("cfc");
        expect(await commit(session, tx)).toBeUndefined();
      }

      const { held, used } = labelTable(session);
      expect(held - used).toBeGreaterThan(UNUSED_LABELS);
      expect(held - used).toBeLessThanOrEqual(used);
    });

    it("holds no more labels that no row names than the bound, across a hundred writes that each change one member's label", async () => {
      const session = connect();
      await seed(session);
      await seedNumberedNotes(session, 100);

      const unused: number[] = [];
      let whole = 0;
      for (let index = 0; index < 100; index++) {
        const tx = writeNumberedNoteUnreadTo(session, index, ["a"]);
        if (prepare(session, tx).includes("cfc")) whole++;
        expect(await commit(session, tx)).toBeUndefined();
        unused.push(unusedLabels(session));
      }

      // The map reaches the bound, so a persist does not write the envelope
      // whole before it has to, and never holds more.
      expect(maxOf(unused)).toBe(UNUSED_LABELS);
      expect(whole).toBeGreaterThan(2);
      expect(labelTable(session).used).toBeLessThan(UNUSED_LABELS);
      const { value, entries } = await stored();
      expect((value as Shared).a).toBe("s99");
      expect(derivedRows(entries)).toEqual([
        "a shape",
        "a value",
        "c shape",
        "c value",
      ]);
    });

    it("writes the envelope whole where the document stores a version-2 envelope", async () => {
      const older = connect(false);
      const session = connect();
      await seed(older);
      expect((await stored()).version).toBe(2);

      const writes = prepare(session, copyNoteTo(session, "a"));

      expect(writes).toEqual(["cfc"]);
    });
  });

  describe("two sessions that each prepare before the other's commit reaches them", () => {
    it("stores the rows of both where they label different members", async () => {
      const first = connect();
      const second = connect();
      await seed(first);

      const firstTx = copyNoteTo(first, "a");
      const secondTx = copyNoteTo(second, "b");
      expect(await commit(first, firstTx)).toBeUndefined();
      expect(await commit(second, secondTx)).toBeUndefined();

      const { value, entries } = await stored();
      expect(value).toEqual({
        a: "s for a",
        b: "s for b",
        c: "s for c",
        d: { x: "one", y: "one" },
        m: {},
      });
      expect(derivedRows(entries)).toEqual([
        "a shape",
        "a value",
        "b shape",
        "b value",
        "c shape",
        "c value",
      ]);
    });

    it("refuses the second commit as a conflict where both remove one row, though neither read the member's value", async () => {
      // Neither commit carries a read of the value it replaces, so the read
      // that makes the second one stale is the read of the row it removes.

      const first = connect();
      const second = connect();
      await seed(first, ["a", "b"]);

      const firstTx = writeUnreadLiteralTo(first, "a", "x");
      const secondTx = writeUnreadLiteralTo(second, "a", "y");
      expect(await commit(first, firstTx)).toBeUndefined();
      const refusal = await commit(second, secondTx);

      expect(refusal?.name).toBe("ConflictError");
      const { value, entries } = await stored();
      expect(value).toEqual({
        a: "x",
        b: "s for b",
        c: "one",
        d: { x: "one", y: "one" },
        m: {},
      });
      expect(derivedRows(entries)).toEqual(["a shape", "b shape", "b value"]);
    });

    it("stores what both leave where neither read the member's value and they remove rows of different members", async () => {
      const first = connect();
      const second = connect();
      await seed(first, ["a", "b"]);

      const firstTx = writeUnreadLiteralTo(first, "a", "x");
      const secondTx = writeUnreadLiteralTo(second, "b", "y");
      expect(await commit(first, firstTx)).toBeUndefined();
      expect(await commit(second, secondTx)).toBeUndefined();

      const { value, entries } = await stored();
      expect(value).toEqual({
        a: "x",
        b: "y",
        c: "one",
        d: { x: "one", y: "one" },
        m: {},
      });
      expect(derivedRows(entries)).toEqual(["a shape", "b shape"]);
    });

    it("refuses the second commit as a conflict where it replaces a member whole and the first labeled a path beneath that member", async () => {
      // The second commit writes no row the first wrote, and read no value.
      // What makes it stale is its read of the node of the member it
      // replaced, beneath which the first added rows.

      const first = connect();
      const second = connect();
      await seed(first);

      const firstTx = writeNoteUnreadTo(first, ["d", "x"]);
      const secondTx = writeNoteUnreadTo(second, ["d"]);
      for (const path of prepare(second, secondTx)) {
        expect(path).toMatch(/^cfc\/labelMap\/rows\/\.d\//);
      }
      expect(await commit(first, firstTx)).toBeUndefined();
      const refusal = await commit(second, secondTx);

      const { value, entries } = await stored();
      expect(refusal?.name).toBe("ConflictError");
      expect(value).toEqual({
        a: "one",
        b: "one",
        c: "s for c",
        d: { x: "s", y: "one" },
        m: {},
      });
      expect(derivedRows(entries)).toEqual([
        "c shape",
        "c value",
        "d/x shape",
        "d/x value",
      ]);
    });

    it("refuses the second commit as a conflict where it writes `rows` whole and the first labeled another member", async () => {
      // The second commit read no value and wrote no row the first wrote.
      // What makes it stale is its read of `rows`, which it replaces.

      const first = connect();
      const second = connect();
      await seed(first);

      const firstTx = writeNoteUnreadToEach(first, [["a"]]);
      const secondTx = writeNoteUnreadToEach(second, MANY);
      expect(prepare(second, secondTx)).toEqual(["cfc/labelMap/rows"]);
      expect(await commit(first, firstTx)).toBeUndefined();
      const refusal = await commit(second, secondTx);

      const { value, entries } = await stored();
      expect(refusal?.name).toBe("ConflictError");
      expect(value).toEqual({
        a: "s",
        b: "one",
        c: "s for c",
        d: { x: "one", y: "one" },
        m: {},
      });
      expect(derivedRows(entries)).toEqual([
        "a shape",
        "a value",
        "c shape",
        "c value",
      ]);
    });

    it("refuses the second commit as a conflict where it labels one member and the first wrote `rows` whole", async () => {
      const first = connect();
      const second = connect();
      await seed(first);

      const firstTx = writeNoteUnreadToEach(first, MANY);
      const secondTx = writeNoteUnreadToEach(second, [["a"]]);
      expect(prepare(first, firstTx)).toEqual(["cfc/labelMap/rows"]);
      expect(await commit(first, firstTx)).toBeUndefined();
      const refusal = await commit(second, secondTx);

      const { value, entries } = await stored();
      expect(refusal?.name).toBe("ConflictError");
      expect(value).toEqual({
        a: "one",
        b: "one",
        c: "s for c",
        d: { x: "one", y: "one" },
        m: MANY_WRITTEN,
      });
      expect(derivedRows(entries).length).toBe(2 * MANY.length + 2);
      expect(derivedRows(entries)).not.toContain("a value");
    });

    it("refuses the second commit as a conflict where it writes the envelope whole to drop the labels no row names and the first labeled another member", async () => {
      // The second commit read no value of the document and wrote no row
      // the first wrote. What makes it stale is its read of the envelope,
      // which it replaces.

      const first = connect();
      const second = connect();
      await seed(first);
      await seedNumberedNotes(first, 2 * UNUSED_LABELS);
      const next = await leaveUnusedLabels(second);
      await deliver();

      const firstTx = copyNoteTo(first, "b");
      const secondTx = writeNumberedNoteUnreadTo(second, next, ["a"]);
      expect(prepare(second, secondTx)).toEqual(["cfc"]);
      expect(await commit(first, firstTx)).toBeUndefined();
      const refusal = await commit(second, secondTx);

      const { value, entries } = await stored();
      expect(refusal?.name).toBe("ConflictError");
      expect(value).toEqual({
        a: `s${next - 1}`,
        b: "s for b",
        c: "s for c",
        d: { x: "one", y: "one" },
        m: {},
      });
      expect(derivedRows(entries)).toEqual([
        "a shape",
        "a value",
        "b shape",
        "b value",
        "c shape",
        "c value",
      ]);
    });

    it("refuses a commit that labels a member as a conflict where the other session wrote the envelope whole first to drop the labels no row names", async () => {
      const first = connect();
      const second = connect();
      await seed(first);
      await seedNumberedNotes(first, 2 * UNUSED_LABELS);
      const next = await leaveUnusedLabels(second);
      await deliver();

      const firstTx = copyNoteTo(first, "b");
      const secondTx = writeNumberedNoteUnreadTo(second, next, ["a"]);
      expect(prepare(second, secondTx)).toEqual(["cfc"]);
      expect(await commit(second, secondTx)).toBeUndefined();
      const refusal = await commit(first, firstTx);

      const { value, entries } = await stored();
      expect(refusal?.name).toBe("ConflictError");
      expect(value).toEqual({
        a: `s${next}`,
        b: "one",
        c: "s for c",
        d: { x: "one", y: "one" },
        m: {},
      });
      expect(derivedRows(entries)).toEqual([
        "a shape",
        "a value",
        "c shape",
        "c value",
      ]);
    });

    it("refuses the second commit as a conflict where both change the schema the envelope names", async () => {
      const first = connect();
      const second = connect();
      await seed(first);

      const firstTx = copyNoteThroughDeclaringSchemaTo(first, "a");
      const secondTx = copyNoteThroughDeclaringSchemaTo(second, "b");
      expect(prepare(first, firstTx)).toContain("cfc/schemaHash");
      expect(prepare(second, secondTx)).toContain("cfc/schemaHash");
      expect(await commit(first, firstTx)).toBeUndefined();
      const refusal = await commit(second, secondTx);

      expect(refusal?.name).toBe("ConflictError");
    });

    it("refuses a commit that labels a member as a conflict where the other session changed the schema the envelope names first", async () => {
      const first = connect();
      const second = connect();
      await seed(first);

      const firstTx = copyNoteThroughDeclaringSchemaTo(first, "a");
      const secondTx = copyNoteTo(second, "b");
      expect(prepare(second, secondTx)).not.toContain("cfc/schemaHash");
      expect(await commit(first, firstTx)).toBeUndefined();
      const refusal = await commit(second, secondTx);

      expect(refusal?.name).toBe("ConflictError");
    });

    it("refuses a commit that changes the schema the envelope names as a conflict where the other session labeled a member first", async () => {
      const first = connect();
      const second = connect();
      await seed(first);

      const firstTx = copyNoteTo(first, "a");
      const secondTx = copyNoteThroughDeclaringSchemaTo(second, "b");
      expect(await commit(first, firstTx)).toBeUndefined();
      const refusal = await commit(second, secondTx);

      expect(refusal?.name).toBe("ConflictError");
    });

    it("refuses a commit that labels a member as a conflict where the other session replaced the envelope whole first", async () => {
      // A session that does not write version 3 replaces the envelope with a
      // version-2 one when its labels change, which leaves no tree for a row
      // to be written into.

      const older = connect(false);
      const session = connect();
      await seed(session);

      const olderTx = copyNoteTo(older, "a");
      const sessionTx = copyNoteTo(session, "b");
      expect(prepare(older, olderTx)).toEqual(["cfc"]);
      expect(await commit(older, olderTx)).toBeUndefined();
      const refusal = await commit(session, sessionTx);

      expect(refusal?.name).toBe("ConflictError");
      const { version, entries } = await stored();
      expect(version).toBe(2);
      expect(derivedRows(entries)).toEqual([
        "a shape",
        "a value",
        "c shape",
        "c value",
      ]);
    });
  });
});
