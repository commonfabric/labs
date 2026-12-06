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
 * A piece with a per-user `Private<string>` draft, a per-session one, and an
 * unlabeled per-user note; the draft and the note each have a handler that
 * writes them into a cell the whole space shares. The label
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
        type PerSession,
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
        tab: PerSession<Writable<string>>;
        note: PerUser<Writable<string>>;
        wall: Writable<string>;
        board: Writable<string>;
        postDraft: ReturnType<typeof post>;
        postNote: ReturnType<typeof post>;
        overwrite: ReturnType<typeof post>;
      }>(() => {
        const draft = new Writable.perUser<Private<string>>("");
        const tab = new Writable.perSession<Private<string>>("");
        const note = new Writable.perUser<string>("");
        const wall = new Writable.perSpace<string>("");
        const board = new Writable.perSpace<string>("");
        return {
          draft,
          tab,
          note,
          wall,
          board,
          postDraft: post({ from: draft, to: wall }),
          postNote: post({ from: note, to: board }),
          overwrite: post({ from: note, to: wall }),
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
  const typeInto = async (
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
      if (envelope.status === "none") return [];
      if (envelope.status !== "loaded") {
        throw new Error(`Stored envelope is ${envelope.status}`);
      }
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
   * What `as` reads at the cell `piece`'s `field` resolves to for them, from
   * a runtime opened after every write, whose read ceiling admits them alone:
   * the value, or the message of the refusal.
   */
  const readAs = async (
    as: Identity,
    piece: Cell<Record<string, unknown>>,
    field: string,
  ): Promise<{ value: unknown } | { refused: string }> => {
    const link = piece.key(field).resolveAsCell().getAsNormalizedFullLink();
    const storageManager = EmulatedStorageManager.connectTo(server, { as });
    const runtime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager,
      cfcReadMaxConfidentiality: [cfcAtom.user(as.did())],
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
      (await typeInto(visitorRuntime, visitorPiece, "draft", "visitor's"))
        .error,
    ).toBeUndefined();
    expect((await typeInto(ownerRuntime, ownerPiece, "draft", "owner's")).error)
      .toBeUndefined();

    expect(ownerPiece.key("draft").get()).toBe("owner's");
    expect(visitorPiece.key("draft").get()).toBe("visitor's");
    expect(storedReaders(ownerRuntime, ownerPiece, "draft")).toEqual([
      cfcAtom.user(owner.did()),
    ]);
    expect(storedReaders(visitorRuntime, visitorPiece, "draft")).toEqual([
      cfcAtom.user(visitor.did()),
    ]);
    expect(await readAs(owner, ownerPiece, "draft")).toEqual({
      value: "owner's",
    });
  });

  it("labels a person's instance for them when what they type is its first write", async () => {
    // The visitor loads the piece and never starts it, so nothing has filled
    // their instance of the draft when the write arrives.

    const [ownerRuntime, visitorRuntime] = runtimes as [Runtime, Runtime];
    const ownerPiece = await openPiece(ownerRuntime, true);
    const visitorPiece = visitorRuntime.getCell<Record<string, unknown>>(
      space,
      "private-ui-write-piece",
      ownerPiece.schema,
    );
    await visitorPiece.sync();
    expect(storedReaders(visitorRuntime, visitorPiece, "draft")).toEqual([]);

    expect(
      (await typeInto(visitorRuntime, visitorPiece, "draft", "visitor's"))
        .error,
    ).toBeUndefined();

    expect(storedReaders(visitorRuntime, visitorPiece, "draft")).toEqual([
      cfcAtom.user(visitor.did()),
    ]);
  });

  it("labels what a person types into a per-session `Private` cell for them alone", async () => {
    const [ownerRuntime] = runtimes as [Runtime, Runtime];
    const piece = await openPiece(ownerRuntime, true);

    expect((await typeInto(ownerRuntime, piece, "tab", "this tab's")).error)
      .toBeUndefined();

    expect(piece.key("tab").get()).toBe("this tab's");
    expect(storedReaders(ownerRuntime, piece, "tab")).toEqual([
      cfcAtom.user(owner.did()),
    ]);
  });

  it("stores what a person types into an unlabeled per-user cell with no reader clause", async () => {
    const [ownerRuntime] = runtimes as [Runtime, Runtime];
    const piece = await openPiece(ownerRuntime, true);

    expect((await typeInto(ownerRuntime, piece, "note", "a note")).error)
      .toBeUndefined();

    expect(piece.key("note").get()).toBe("a note");
    expect(storedReaders(ownerRuntime, piece, "note")).toEqual([]);
  });

  describe("a handler's write of a typed `Private` value into a cell its piece made", () => {
    // A cell a piece made is a store the runtime owns, which takes the label
    // of what is written into it in place of refusing the write, under
    // `docs/specs/cfc-enforcement-matrix.md`, "Runtime-owned-store derived
    // admission". The unlabeled note beside the draft is the control: the same
    // handler over it leaves its shared cell readable.

    /** The visitor's piece, with the draft and the note typed and posted. */
    const posted = async () => {
      const [ownerRuntime, visitorRuntime] = runtimes as [Runtime, Runtime];
      await openPiece(ownerRuntime, true);
      const piece = await openPiece(visitorRuntime, false);
      for (
        const [field, value] of [["draft", "a secret"], ["note", "a note"]]
      ) {
        expect((await typeInto(visitorRuntime, piece, field!, value!)).error)
          .toBeUndefined();
      }
      await send(visitorRuntime, piece, "postNote");
      await send(visitorRuntime, piece, "postDraft");
      return { visitorRuntime, piece };
    };

    it("commits, and labels the cell for the writer alone", async () => {
      const { visitorRuntime, piece } = await posted();

      // The cell's existence entry and its value entry each name the visitor.
      expect(piece.key("wall").get()).toBe("a secret");
      expect(new Set(storedReaders(visitorRuntime, piece, "wall"))).toEqual(
        new Set([cfcAtom.user(visitor.did())]),
      );
      expect(piece.key("board").get()).toBe("a note");
      expect(storedReaders(visitorRuntime, piece, "board")).toEqual([]);
    });

    it("refuses the other person's read of the cell under a read ceiling admitting them alone, and not their read of the control", async () => {
      const { piece } = await posted();

      expect(await readAs(owner, piece, "board")).toEqual({ value: "a note" });
      expect(await readAs(owner, piece, "wall")).toEqual({
        refused: expect.stringMatching(/read ceiling/),
      });
    });

    it("still refuses that read after an unlabeled value is written over the cell", async () => {
      const { visitorRuntime, piece } = await posted();

      await send(visitorRuntime, piece, "overwrite");

      expect(piece.key("wall").get()).toBe("a note");
      expect(await readAs(owner, piece, "wall")).toEqual({
        refused: expect.stringMatching(/read ceiling/),
      });
    });
  });
});
