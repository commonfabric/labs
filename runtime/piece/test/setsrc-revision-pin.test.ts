/**
 * A source update pinned on the revision its caller read
 * (`PatternUpdateOptions.expectedRevision`), and one that appends its
 * revision under an id the caller chose (`PatternUpdateOptions.revisionId`).
 * Two runtimes share one store, so each writer below reads and commits as a
 * separate client would.
 */

import { expect } from "@std/expect";
import { stub } from "@std/testing/mock";
import { createSession, Identity } from "@commonfabric/identity";
import {
  getPatternIdentityRef,
  getPieceSourceRevisions,
  getPieceSourceSnapshot,
  PIECE_SOURCE_MOVED,
  Runtime,
  type RuntimeProgram,
} from "@commonfabric/runner";
import { StorageManager } from "@commonfabric/runner/storage/cache.deno";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import {
  isCallerSourceRevisionId,
  type PieceController,
  PieceSourceChangedError,
  PieceSourceRevisionExistsError,
} from "../src/ops/piece-controller.ts";
import { PiecesController } from "../src/ops/pieces-controller.ts";

const signer = await Identity.fromPassphrase("setsrc revision pin");

/** A program whose pattern differs from every other `named` one. */
function named(
  name: string,
  n: "number" | "string" = "number",
): RuntimeProgram {
  return {
    main: "/main.tsx",
    files: [{
      name: "/main.tsx",
      contents: [
        "import { NAME, pattern } from 'commonfabric';",
        `export default pattern<{ n?: ${n} }>(({ n }) => ({`,
        `  [NAME]: '${name}',`,
        "  n,",
        "}));",
        "",
      ].join("\n"),
    }],
  };
}

describe("setsrc revision pin", () => {
  let storageManager: ReturnType<typeof StorageManager.emulate>;
  let runtime: Runtime;
  let other: Runtime;
  let pieces: PiecesController;
  let otherPieces: PiecesController;

  beforeEach(async () => {
    storageManager = StorageManager.emulate({ as: signer });
    runtime = new Runtime({
      apiUrl: new URL("http://toolshed.test"),
      storageManager,
    });
    const space = await runtime.createSpace();
    pieces = new PiecesController(
      createSession({ identity: signer, spaceDid: space }),
      runtime,
    );
    await pieces.synced();
    other = new Runtime({
      apiUrl: new URL("http://toolshed.test"),
      storageManager,
    });
    otherPieces = new PiecesController(
      createSession({ identity: signer, spaceDid: space }),
      other,
    );
    await otherPieces.synced();
  });

  afterEach(async () => {
    await other?.dispose({ closeStorage: false });
    await runtime?.dispose();
    await storageManager?.close();
  });

  /** Where `piece`'s source stands now, as a reader of the store sees it. */
  async function state(piece: PieceController) {
    await pieces.synced();
    await otherPieces.synced();
    return getPieceSourceSnapshot(piece.getCell())!;
  }

  /** The same piece, as the other runtime's writer opens it. */
  async function otherWriter(piece: PieceController) {
    await pieces.synced();
    await otherPieces.synced();
    return await otherPieces.get(piece.id, false);
  }

  it("refuses, writing nothing, the writer whose revision is stale when another writer's update landed first, naming where the log ends", async () => {
    const piece = await pieces.create(named("P"), { input: {} });
    // Both writers read the piece at the same revision.
    const read = await state(piece);
    const late = await otherWriter(piece);

    const first = await piece.setPattern(named("Q"), {
      expectedRevision: read.revisionId,
    });
    const refusal = await late.setPattern(named("R"), {
      expectedRevision: read.revisionId,
    }).then(() => undefined, (error) => error);

    expect(refusal).toBeInstanceOf(PieceSourceChangedError);
    expect(refusal.message).toContain(first.revisionId);
    const after = await state(piece);
    expect(after.revisionId).toBe(first.revisionId);
    expect(after.pattern).toEqual(first.ref);
  });

  it("refuses a piece moved off a pattern and back since the caller read it, which the pattern pin alone lets through", async () => {
    const piece = await pieces.create(named("P"), { input: {} });
    const read = await state(piece);
    // P -> Q -> P by another writer, after the caller's read.
    const rival = await otherWriter(piece);
    await rival.setPattern(named("Q"));
    const back = await rival.setPattern(named("P"));
    expect(back.ref).toEqual(read.pattern);

    const pinned = await piece.setPattern(named("R"), {
      expectedPattern: read.pattern,
      expectedRevision: read.revisionId,
    }).then(() => undefined, (error) => error);
    expect(pinned).toBeInstanceOf(PieceSourceChangedError);
    expect(pinned.message).toContain(back.revisionId);
    expect((await state(piece)).revisionId).toBe(back.revisionId);

    // The pattern pin alone takes the piece for unchanged and writes.
    const unpinned = await piece.setPattern(named("R"), {
      expectedPattern: read.pattern,
    });
    expect((await state(piece)).revisionId).toBe(unpinned.revisionId);
  });

  it("refuses an update pinned on a revision only when another write lands between its read and its commit, though the pattern is unchanged", async () => {
    const piece = await pieces.create(named("P"), { input: {} });
    const read = await state(piece);
    const held = await otherWriter(piece);
    // Hold the update between its read of the piece and its commit.
    const entered = Promise.withResolvers<void>();
    const released = Promise.withResolvers<void>();
    const prepare = other.patternManager.prepareSourceUpdate.bind(
      other.patternManager,
    );
    using _held = stub(
      other.patternManager,
      "prepareSourceUpdate",
      async (...args) => {
        const prepared = await prepare(...args);
        entered.resolve();
        await released.promise;
        return prepared;
      },
    );
    const racing = held.setPattern(named("Q"), {
      expectedRevision: read.revisionId,
    });
    await entered.promise;
    const rewrite = await piece.setPattern(named("P"));
    expect(rewrite.ref).toEqual(read.pattern);
    released.resolve();

    const refusal = await racing.then(() => undefined, (error) => error);
    expect(refusal).toBeInstanceOf(PieceSourceChangedError);
    expect(refusal.message).toBe(
      `Another write changed the piece's source after this change read it ` +
        `on ${read.pattern.identity}#${read.pattern.symbol}, so the change ` +
        `did not commit.`,
    );
    const after = await state(piece);
    expect(after.revisionId).toBe(rewrite.revisionId);
    expect(after.pattern).toEqual(read.pattern);
  });

  it("refuses a check pinned on a revision only when another write moves the piece to that revision while the check loads the pattern it judges", async () => {
    // The check loads the pattern it judges the candidate against, then reads
    // where the log ends to compare the pin. Here the other writer lands Q,
    // as the revision the check was pinned to, between the two: the pin then
    // holds over Q, and the verdict would be about P.
    const piece = await pieces.create(named("P"), { input: {} });
    await state(piece);
    const writer = await otherWriter(piece);
    const loaded = Promise.withResolvers<void>();
    const released = Promise.withResolvers<void>();
    const load = runtime.patternManager.loadPatternByIdentity.bind(
      runtime.patternManager,
    );
    using _held = stub(
      runtime.patternManager,
      "loadPatternByIdentity",
      async (...args) => {
        const pattern = await load(...args);
        loaded.resolve();
        await released.promise;
        return pattern;
      },
    );
    const checking = piece.checkPattern(named("R"), {
      expectedRevision: "cfs-lands-during-the-check",
    });
    await loaded.promise;
    await writer.setPattern(named("Q"), {
      revisionId: "cfs-lands-during-the-check",
    });
    await state(piece);
    await piece.getCell().pull();
    released.resolve();

    const refusal = await checking.then(() => undefined, (error) => error);
    expect(refusal).toBeInstanceOf(PieceSourceChangedError);
  });

  it("refuses as moved an update pinned on a revision only when another write moves the piece to that revision while the update loads the pattern it judges against", async () => {
    // As for the check above: the update loads P, the other writer lands Q
    // as the pinned revision, and the pin then holds over Q while the
    // candidate would be judged against P. The candidate's input type is
    // Q's, which P's does not accept, so judged against P it is refused as
    // incompatible.

    const piece = await pieces.create(named("P"), { input: {} });
    await state(piece);
    const writer = await otherWriter(piece);
    const loaded = Promise.withResolvers<void>();
    const released = Promise.withResolvers<void>();
    const load = runtime.patternManager.loadPatternByIdentity.bind(
      runtime.patternManager,
    );
    using _held = stub(
      runtime.patternManager,
      "loadPatternByIdentity",
      async (...args) => {
        const pattern = await load(...args);
        loaded.resolve();
        await released.promise;
        return pattern;
      },
    );
    const updating = piece.setPattern(named("R", "string"), {
      expectedRevision: "cfs-lands-during-the-write",
    });
    await loaded.promise;
    const landed = await writer.setPattern(named("Q", "string"), {
      dangerouslyAllowIncompatibleSchema: true,
      revisionId: "cfs-lands-during-the-write",
    });
    await state(piece);
    await piece.getCell().pull();
    released.resolve();

    const refusal = await updating.then(() => undefined, (error) => error);
    expect(refusal).toBeInstanceOf(PieceSourceChangedError);
    expect((await state(piece)).revisionId).toBe("cfs-lands-during-the-write");
    expect(getPieceSourceRevisions(piece.getCell()).at(-1)?.pattern)
      .toEqual(landed.ref);
  });

  it("refuses as held, writing nothing, an update whose id another writer lands between its read and its commit", async () => {
    const piece = await pieces.create(named("P"), { input: {} });
    const held = await otherWriter(piece);
    // Hold the update between its read of the piece and its commit.
    const entered = Promise.withResolvers<void>();
    const released = Promise.withResolvers<void>();
    const prepare = other.patternManager.prepareSourceUpdate.bind(
      other.patternManager,
    );
    using _held = stub(
      other.patternManager,
      "prepareSourceUpdate",
      async (...args) => {
        const prepared = await prepare(...args);
        entered.resolve();
        await released.promise;
        return prepared;
      },
    );
    const racing = held.setPattern(named("Q"), { revisionId: "same-id" });
    await entered.promise;
    const landed = await piece.setPattern(named("R"), {
      revisionId: "same-id",
    });
    released.resolve();

    const refusal = await racing.then(() => undefined, (error) => error);
    expect(refusal).toBeInstanceOf(PieceSourceRevisionExistsError);
    expect(refusal.message).toContain("same-id");
    const log = getPieceSourceRevisions(piece.getCell());
    expect(log.filter((revision) => revision.revisionId === "same-id"))
      .toEqual([expect.objectContaining({ pattern: landed.ref })]);
    expect((await state(piece)).revisionId).toBe("same-id");
  });

  it("refuses an update pinned `null`, to an empty log, once the log holds a revision", async () => {
    const piece = await pieces.create(named("P"), { input: {} });
    const landed = await piece.setPattern(named("Q"));

    const refusal = await piece.setPattern(named("R"), {
      expectedRevision: null,
    }).then(() => undefined, (error) => error);

    expect(refusal).toBeInstanceOf(PieceSourceChangedError);
    expect(refusal.message).toContain("this write was proved against one");
    expect(refusal.message).toContain("is empty");
    expect((await state(piece)).revisionId).toBe(landed.revisionId);
  });

  it("appends the revision under the id the caller chose, and the receipt and the log's head name it", async () => {
    const piece = await pieces.create(named("P"), { input: {} });

    const receipt = await piece.setPattern(named("Q"), {
      revisionId: "cfs-11111111-2222-4333-8444-555555555555",
    });

    expect(receipt.revisionId).toBe(
      "cfs-11111111-2222-4333-8444-555555555555",
    );
    expect((await state(piece)).revisionId).toBe(receipt.revisionId);
    expect(getPieceSourceRevisions(piece.getCell()).at(-1)).toMatchObject({
      revisionId: receipt.revisionId,
      operation: "edit",
      pattern: receipt.ref,
    });
  });

  it("refuses as held, writing nothing, an id the log already holds, whatever the pins: a retry of a write that landed, and another writer's id", async () => {
    const piece = await pieces.create(named("P"), { input: {} });
    const read = await state(piece);
    const landed = await piece.setPattern(named("Q"), {
      expectedPattern: read.pattern,
      expectedRevision: read.revisionId,
      revisionId: "write-1",
    });

    // The retry of a write whose answer was lost, pinned as before: both
    // pins no longer hold, and the held id is what it hears.
    const retry = await piece.setPattern(named("Q"), {
      expectedPattern: read.pattern,
      expectedRevision: read.revisionId,
      revisionId: "write-1",
    }).then(() => undefined, (error) => error);
    expect(retry).toBeInstanceOf(PieceSourceRevisionExistsError);
    expect(retry.message).toContain("write-1");
    expect(retry.message).toContain("as its latest revision");

    // Unpinned, the id alone refuses it.
    const duplicate = await piece.setPattern(named("R"), {
      revisionId: "write-1",
    }).then(() => undefined, (error) => error);
    expect(duplicate).toBeInstanceOf(PieceSourceRevisionExistsError);
    expect(duplicate).toBeInstanceOf(PieceSourceChangedError);
    expect(duplicate.message).toContain("as its latest revision");

    // Another writer, after one more write, picking an id already held.
    await piece.setPattern(named("R"));
    const rival = await otherWriter(piece);
    const taken = await rival.setPattern(named("S"), {
      revisionId: "write-1",
    }).then(() => undefined, (error) => error);
    expect(taken).toBeInstanceOf(PieceSourceRevisionExistsError);
    expect(taken.message).not.toContain("as its latest revision");

    const log = getPieceSourceRevisions(piece.getCell());
    expect(log.filter((revision) => revision.revisionId === "write-1"))
      .toHaveLength(1);
    expect(log.find((revision) => revision.revisionId === "write-1")?.pattern)
      .toEqual(landed.ref);
  });

  it("fails with the update's own error, not `PieceSourceRevisionExistsError`, when that error quotes the held-id text and the log does not hold the id", async () => {
    const piece = await pieces.create(named("P"), { input: {} });
    const before = await state(piece);
    // A candidate the compiler refuses, whose diagnostic quotes the text the
    // runner's duplicate check throws.
    const quoting: RuntimeProgram = {
      main: "/main.tsx",
      files: [{
        name: "/main.tsx",
        contents: [
          "import { pattern } from 'commonfabric';",
          "const note: number = 'piece source revision ID already exists';",
          "export default pattern<{ n?: number }>(({ n }) => ({ n, note }));",
          "",
        ].join("\n"),
      }],
    };

    const failure = await piece.setPattern(quoting, {
      revisionId: "cfs-never-written",
    }).then(() => undefined, (error) => error);

    expect(failure).toBeInstanceOf(Error);
    expect(failure).not.toBeInstanceOf(PieceSourceChangedError);
    const after = await state(piece);
    expect(after.revisionId).toBe(before.revisionId);
    expect(
      getPieceSourceRevisions(piece.getCell()).map((r) => r.revisionId),
    ).not.toContain("cfs-never-written");
  });

  it("fails a pinned update with its own error, not `PieceSourceChangedError`, when that error quotes the moved-source text", async () => {
    const piece = await pieces.create(named("P"), { input: {} });
    const read = await state(piece);
    const quoting: RuntimeProgram = {
      main: "/main.tsx",
      files: [{
        name: "/main.tsx",
        contents: [
          "import { pattern } from 'commonfabric';",
          `const note: number = '${PIECE_SOURCE_MOVED}';`,
          "export default pattern<{ n?: number }>(({ n }) => ({ n, note }));",
          "",
        ].join("\n"),
      }],
    };

    const failure = await piece.setPattern(quoting, {
      expectedPattern: read.pattern,
      expectedRevision: read.revisionId,
    }).then(() => undefined, (error) => error);

    expect(failure).toBeInstanceOf(Error);
    expect(failure).not.toBeInstanceOf(PieceSourceChangedError);
  });

  it("refuses an id not in the caller's form before reading the piece", async () => {
    const piece = await pieces.create(named("P"), { input: {} });
    const before = await state(piece);
    for (
      const id of [
        "",
        "none",
        "-leading-dash",
        "has space",
        "slash/inside",
        "x".repeat(129),
      ]
    ) {
      expect(isCallerSourceRevisionId(id)).toBe(false);
      await expect(piece.setPattern(named("Q"), { revisionId: id }))
        .rejects.toThrow("A source revision id is");
      await expect(piece.checkPattern(named("Q"), { revisionId: id }))
        .rejects.toThrow("A source revision id is");
    }
    expect((await state(piece)).revisionId).toBe(before.revisionId);
    for (
      const id of [
        crypto.randomUUID(),
        "cfs-1",
        "a",
        "x".repeat(128),
        "ns:id.v2_x",
      ]
    ) {
      expect(isCallerSourceRevisionId(id)).toBe(true);
    }
  });

  it("refuses an id that is not a string, which the form's pattern would read as one, and leaves the log readable by another runtime", async () => {
    const piece = await pieces.create(named("P"), { input: {} });
    const before = await state(piece);
    // A JavaScript caller, past the type checker.
    for (const id of [123, true, ["cfs-1"]] as unknown as string[]) {
      expect(isCallerSourceRevisionId(id)).toBe(false);
      await expect(piece.setPattern(named("Q"), { revisionId: id }))
        .rejects.toThrow("A source revision id is");
    }

    const reader = await otherWriter(piece);
    expect(getPieceSourceRevisions(reader.getCell()).at(-1)?.revisionId)
      .toBe(before.revisionId);
  });

  it("leaves a piece's pattern where it was when the pin refuses", async () => {
    const piece = await pieces.create(named("P"), { input: {} });
    const before = getPatternIdentityRef(piece.getCell());
    await expect(
      piece.setPattern(named("Q"), { expectedRevision: "no-such-revision" }),
    ).rejects.toThrow(PieceSourceChangedError);
    expect(getPatternIdentityRef(piece.getCell())).toEqual(before);
  });
});
