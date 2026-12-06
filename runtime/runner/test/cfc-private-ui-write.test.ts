import { expect } from "@std/expect";

import { cfcAtom } from "@commonfabric/api/cfc";
import { Identity } from "@commonfabric/identity";
import type * as MemoryV2Server from "@commonfabric/memory/v2/server";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import type { Cell } from "../src/cell.ts";
import { loadStoredCfcEnvelope } from "../src/cfc/prepare.ts";
import { Runtime } from "../src/runtime.ts";
import { EmulatedStorageManager } from "../src/storage/v2-emulate.ts";
import { newSharedServer } from "./memory-v2-test-utils.ts";

const owner = await Identity.fromPassphrase("private ui write owner");
const visitor = await Identity.fromPassphrase("private ui write visitor");
// A space neither person's identity names, since a space named by a person's
// own identity admits that person's label.
const space = (await Identity.fromPassphrase("private ui write space")).did();

/**
 * A piece with a `Private<string>` draft and an unlabeled per-user note, each
 * with a handler that writes it into a cell the whole space shares. The label
 * is declared where the draft is constructed, and the handler and the result
 * name the cell by its scope alone.
 */
const program = {
  main: "/main.tsx",
  files: [{
    name: "/main.tsx",
    contents: `
      import {
        handler,
        pattern,
        type PerUser,
        type Private,
        Writable,
      } from "commonfabric";
      const post = handler<
        void,
        { from: Writable<string>; to: Writable<string> }
      >((_, { from, to }) => to.set(from.get()));
      export default pattern<Record<string, never>, {
        draft: PerUser<Writable<string>>;
        note: PerUser<Writable<string>>;
        wall: Writable<string>;
        board: Writable<string>;
        postDraft: ReturnType<typeof post>;
        postNote: ReturnType<typeof post>;
      }>(() => {
        const draft = new Writable.perUser<Private<string>>("");
        const note = new Writable.perUser<string>("");
        const wall = new Writable.perSpace<string>("");
        const board = new Writable.perSpace<string>("");
        return {
          draft,
          note,
          wall,
          board,
          postDraft: post({ from: draft, to: wall }),
          postNote: post({ from: note, to: board }),
        };
      });
    `,
  }],
};

describe("cfc-private-ui-write", () => {
  // Two runtimes on one server model two people using one piece in a social
  // space, each under an identity of their own and at the `enforce-strict`
  // default. Each types into the piece's `Private<string>` draft the way a
  // `$value` binding writes: `Runtime.commitUiCellWrite()` with `blind: true`,
  // through the cell the piece's result links to.

  let server: MemoryV2Server.Server;
  let storages: EmulatedStorageManager[];
  let runtimes: Runtime[];

  beforeEach(() => {
    server = newSharedServer();
    storages = [owner, visitor].map((as) =>
      EmulatedStorageManager.connectTo(server, { as })
    );
    runtimes = storages.map((storageManager) =>
      new Runtime({ apiUrl: new URL(import.meta.url), storageManager })
    );
  });

  afterEach(async () => {
    for (const [index, runtime] of runtimes.entries()) {
      runtime.runner.stopAll();
      await runtime.idle();
      await storages[index]!.synced();
    }
    for (const runtime of runtimes) await runtime.dispose();
    for (const storage of storages) await storage.close();
    await server.close();
  });

  /** The piece as `runtime`'s person holds it, started, under its schema. */
  const openPiece = async (
    runtime: Runtime,
    setUp: boolean,
  ): Promise<Cell<Record<string, unknown>>> => {
    const compiled = await runtime.patternManager.compilePattern(program, {
      space,
    });
    const piece = runtime.getCell<Record<string, unknown>>(
      space,
      "private-ui-write-piece",
    );
    await piece.sync();
    if (setUp) {
      const tx = runtime.edit();
      runtime.run(tx, compiled, {}, piece.withTx(tx));
      runtime.prepareTxForCommit(tx);
      expect((await tx.commit().settled).error).toBeUndefined();
    } else {
      await runtime.start(piece);
    }
    await runtime.idle();
    await runtime.runner.idlePieceInstantiationSettlements();
    await runtime.storageManager.synced();
    return piece.asSchema(compiled.resultSchema);
  };

  /** Writes `value` at `piece`'s `field` as a `$value` binding does. */
  const type = async (
    runtime: Runtime,
    piece: Cell<Record<string, unknown>>,
    field: string,
    value: string,
  ) => {
    const result = await runtime.commitUiCellWrite(piece.key(field), value, {
      blind: true,
    });
    await runtime.idle();
    await runtime.storageManager.synced();
    return result;
  };

  /**
   * The confidentiality clauses stored for the document `piece`'s `field`
   * resolves to, at any path.
   */
  const storedReaders = (
    runtime: Runtime,
    piece: Cell<Record<string, unknown>>,
    field: string,
  ): unknown[] => {
    const tx = runtime.edit();
    try {
      const link = piece.key(field).withTx(tx).resolveAsCell()
        .getAsNormalizedFullLink();
      const envelope = loadStoredCfcEnvelope(tx, link);
      if (envelope.status !== "loaded") return [];
      return envelope.metadata.labelMap.entries.flatMap((entry) =>
        entry.label.confidentiality ?? []
      );
    } finally {
      tx.abort();
    }
  };

  /** Sends `piece`'s `stream` an empty event and lets its handler settle. */
  const send = async (
    runtime: Runtime,
    piece: Cell<Record<string, unknown>>,
    stream: string,
  ) => {
    const { error } = await runtime.editWithRetry((tx) => {
      (piece.key(stream).withTx(tx) as Cell<unknown>).send(undefined);
    });
    expect(error).toBeUndefined();
    await runtime.idle();
    await runtime.storageManager.synced();
  };

  /**
   * What the owner reads at the cell `piece`'s `field` resolves to, from a
   * runtime opened after every write, whose read ceiling admits the owner
   * alone: the value, or the message of the refusal.
   */
  const readAsOwner = async (
    piece: Cell<Record<string, unknown>>,
    field: string,
  ): Promise<{ value: unknown } | { refused: string }> => {
    const link = piece.key(field).resolveAsCell().getAsNormalizedFullLink();
    const storageManager = EmulatedStorageManager.connectTo(server, {
      as: owner,
    });
    const runtime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager,
      cfcReadMaxConfidentiality: [cfcAtom.user(owner.did())],
    });
    try {
      const cell = runtime.getCellFromLink(link);
      await cell.sync();
      try {
        return { value: cell.get() };
      } catch (error) {
        return { refused: (error as Error).message };
      }
    } finally {
      await runtime.dispose();
      await storageManager.close();
    }
  };

  it("stores what each person types into a `Private` cell in their own instance, labeled for them alone", async () => {
    const [ownerRuntime, visitorRuntime] = runtimes as [Runtime, Runtime];
    const ownerPiece = await openPiece(ownerRuntime, true);
    const visitorPiece = await openPiece(visitorRuntime, false);

    expect(
      (await type(visitorRuntime, visitorPiece, "draft", "visitor's"))
        .error,
    ).toBeUndefined();
    expect((await type(ownerRuntime, ownerPiece, "draft", "owner's")).error)
      .toBeUndefined();

    expect(ownerPiece.key("draft").get()).toBe("owner's");
    expect(visitorPiece.key("draft").get()).toBe("visitor's");
    expect(storedReaders(ownerRuntime, ownerPiece, "draft")).toEqual([
      cfcAtom.user(owner.did()),
    ]);
    expect(storedReaders(visitorRuntime, visitorPiece, "draft")).toEqual([
      cfcAtom.user(visitor.did()),
    ]);
  });

  it("stores what a person types into an unlabeled per-user cell with no reader clause", async () => {
    const [ownerRuntime] = runtimes as [Runtime, Runtime];
    const piece = await openPiece(ownerRuntime, true);

    expect((await type(ownerRuntime, piece, "note", "a note")).error)
      .toBeUndefined();

    expect(piece.key("note").get()).toBe("a note");
    expect(storedReaders(ownerRuntime, piece, "note")).toEqual([]);
  });

  it("labels a shared cell for the writer alone when a handler writes a typed `Private` value into it, where the other person's read is refused", async () => {
    // A cell the piece owns takes the label of what a handler writes into it
    // and the write commits. The unlabeled note beside the draft is the
    // control: the same handler over it leaves the shared cell readable.

    const [ownerRuntime, visitorRuntime] = runtimes as [Runtime, Runtime];
    await openPiece(ownerRuntime, true);
    const piece = await openPiece(visitorRuntime, false);
    await type(visitorRuntime, piece, "draft", "a secret");
    await type(visitorRuntime, piece, "note", "a note");

    await send(visitorRuntime, piece, "postNote");
    await send(visitorRuntime, piece, "postDraft");

    expect(storedReaders(visitorRuntime, piece, "board")).toEqual([]);
    expect(new Set(storedReaders(visitorRuntime, piece, "wall"))).toEqual(
      new Set([cfcAtom.user(visitor.did())]),
    );
    expect(await readAsOwner(piece, "board")).toEqual({ value: "a note" });
    expect(await readAsOwner(piece, "wall")).toEqual({
      refused: expect.stringMatching(/read ceiling/),
    });
  });
});
